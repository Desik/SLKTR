//! USB crate export inside the IMPORT AND EXPORT window: the page, the work behind it, and what
//! it shows when it is done or stopped.
//!
//! Planning reads the drive and writes nothing. Copying runs on its own thread, so the window can
//! be hidden and the mix goes on. The music on this computer is only read.

use super::{Setup, View};
use crate::{PendingModal, State};
use slktr_core::exchange::{LibraryExchange, Warnings, export_library};
use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
use slktr_core::usb_export::{
    self, Action, LeftOut, Missing, PlayerNote, RenameReason, UsbDrive, UsbList, UsbOptions,
    UsbPlan, UsbProgress, UsbReport, UsbStop, UsbTrack,
};
use slktr_ui::scrollbar::ScrollBarState;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Where an export in the EXPORT tab goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExportTo {
    Computer,
    Usb,
}

/// The lists chosen beside M3U8, which is always included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UsbLists {
    pub rekordbox: bool,
    pub serato: bool,
    pub engine_dj: bool,
}

impl UsbLists {
    pub const DEFAULT: Self = Self {
        rekordbox: true,
        serato: false,
        engine_dj: false,
    };

    pub fn options(self) -> Vec<UsbList> {
        let mut lists = Vec::new();
        if self.rekordbox {
            lists.push(UsbList::Rekordbox);
        }
        if self.serato {
            lists.push(UsbList::Serato);
        }
        if self.engine_dj {
            lists.push(UsbList::EngineDj);
        }
        lists
    }

    pub fn has(self, list: UsbList) -> bool {
        match list {
            UsbList::Rekordbox => self.rekordbox,
            UsbList::Serato => self.serato,
            UsbList::EngineDj => self.engine_dj,
        }
    }

    fn without(mut self, list: UsbList) -> Self {
        match list {
            UsbList::Rekordbox => self.rekordbox = false,
            UsbList::Serato => self.serato = false,
            UsbList::EngineDj => self.engine_dj = false,
        }
        self
    }
}

/// The drives that can be copied to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DriveList {
    Loading,
    Ready(Vec<UsbDrive>),
    Failed(String),
}

/// A list behind a number of CHECK.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UsbPage {
    Main,
    New,
    Unchanged,
    Names,
    Newer,
    Missing,
    Changed,
}

/// One track in a list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UsbRow {
    pub title: String,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UsbNameRow {
    pub title: String,
    pub file: String,
    pub reason: RenameReason,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UsbNewerRow {
    pub title: String,
    pub file: String,
    pub note: PlayerNote,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UsbMissingRow {
    pub title: String,
    pub file: String,
    pub reason: Missing,
}

/// What CHECK and its lists show. Made from a plan, and also made up for snapshots.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UsbShown {
    pub drive: UsbDrive,
    pub drive_id: String,
    pub free: u64,
    pub new: usize,
    pub unchanged: usize,
    pub changed: usize,
    pub renamed: usize,
    pub newer: usize,
    pub missing: usize,
    pub too_large: usize,
    pub ready: usize,
    pub total: usize,
    /// M3U8 playlists, which are also the crates that go over.
    pub playlists: usize,
    pub changed_lists: Vec<String>,
    pub left_out: Vec<(UsbList, LeftOut)>,
    pub has_pioneer: bool,
    pub earlier: usize,
    pub needed: u64,
    pub fits: bool,
    pub warnings: Warnings,
    pub rows_new: Vec<UsbRow>,
    pub rows_unchanged: Vec<UsbRow>,
    pub rows_changed: Vec<UsbRow>,
    pub rows_names: Vec<UsbNameRow>,
    pub rows_newer: Vec<UsbNewerRow>,
    pub rows_missing: Vec<UsbMissingRow>,
    /// The lists that go on the drive, after the drive left some out.
    pub lists: UsbLists,
}

impl UsbShown {
    pub fn blocks(&self, list: UsbList) -> bool {
        self.left_out.iter().any(|(blocked, _)| *blocked == list)
    }
    fn of(plan: &UsbPlan, lists: UsbLists) -> Self {
        let file_of = |place: &str| place.rsplit('/').next().unwrap_or(place).to_owned();
        let source_of = |track: &UsbTrack| {
            track
                .source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let mut shown = Self {
            drive: plan.drive.clone(),
            drive_id: plan.id().to_owned(),
            free: plan.drive.free,
            new: 0,
            unchanged: 0,
            changed: 0,
            renamed: 0,
            newer: 0,
            missing: 0,
            too_large: 0,
            ready: 0,
            total: plan.tracks.len(),
            playlists: plan.playlists,
            changed_lists: plan.changed_lists.clone(),
            left_out: plan.left_out.clone(),
            has_pioneer: plan.has_pioneer,
            earlier: plan.earlier,
            needed: plan.needed,
            fits: plan.fits(),
            warnings: plan.warnings.clone(),
            rows_new: Vec::new(),
            rows_unchanged: Vec::new(),
            rows_changed: Vec::new(),
            rows_names: Vec::new(),
            rows_newer: Vec::new(),
            rows_missing: Vec::new(),
            lists,
        };
        if plan.serato_blocked && !shown.blocks(UsbList::Serato) {
            shown
                .left_out
                .push((UsbList::Serato, LeftOut::OtherLibrary));
        }
        if let Some(reason) = plan.engine_blocked
            && !shown.blocks(UsbList::EngineDj)
        {
            shown.left_out.push((UsbList::EngineDj, reason));
        }
        for (list, _) in &shown.left_out {
            shown.lists = shown.lists.without(*list);
        }
        for track in &plan.tracks {
            let file = file_of(&track.place);
            match track.action {
                Action::Copy | Action::Update => {
                    shown.new += 1;
                    shown.rows_new.push(UsbRow {
                        title: track.title.clone(),
                        file: file.clone(),
                    });
                }
                Action::Unchanged => {
                    shown.unchanged += 1;
                    shown.rows_unchanged.push(UsbRow {
                        title: track.title.clone(),
                        file: file.clone(),
                    });
                }
                Action::Changed => {
                    shown.changed += 1;
                    shown.rows_changed.push(UsbRow {
                        title: track.title.clone(),
                        file: file.clone(),
                    });
                }
                Action::Skip(reason) => {
                    match reason {
                        Missing::NotFound => shown.missing += 1,
                        Missing::TooLarge => shown.too_large += 1,
                    }
                    shown.rows_missing.push(UsbMissingRow {
                        title: track.title.clone(),
                        file: source_of(track),
                        reason,
                    });
                }
            }
            if matches!(track.action, Action::Skip(_)) {
                continue;
            }
            shown.ready += 1;
            if track.renamed {
                shown.renamed += 1;
                shown.rows_names.push(UsbNameRow {
                    title: track.title.clone(),
                    file: file.clone(),
                    reason: track.rename_reason.unwrap_or(RenameReason::Duplicate),
                });
            }
            if let Some(note) = track.players {
                shown.newer += 1;
                shown.rows_newer.push(UsbNewerRow {
                    title: track.title.clone(),
                    file,
                    note,
                });
            }
        }
        shown
    }

    pub fn missing_total(&self) -> usize {
        self.missing + self.too_large
    }
}

fn path_of(list: UsbList, path: &str) -> bool {
    let path = path.to_ascii_lowercase().replace('\\', "/");
    match list {
        UsbList::Rekordbox => path == "slktr/rekordbox.xml",
        UsbList::EngineDj => path == "engine library/database2/m.db",
        UsbList::Serato => path.starts_with("_serato_/subcrates/"),
    }
}

/// A finished plan, and the plan itself when it came from a real check.
pub(crate) struct UsbReady {
    pub shown: UsbShown,
    /// `None` in snapshots, which never copy.
    pub plan: Option<Box<UsbPlan>>,
    /// A made-up check for a snapshot. COPY looks ready but does nothing.
    pub staged: bool,
}

pub(crate) enum UsbPlanState {
    Waiting,
    Ready(Box<UsbReady>),
    Failed(String),
}

/// The copy that runs, or that stopped before the end.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UsbStopped {
    pub drive: UsbDrive,
    pub stop: UsbStop,
    /// Tracks copied by the run that stopped.
    pub copied: usize,
    /// Tracks the run meant to copy.
    pub total: usize,
}

/// What COPY COMPLETE shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UsbDone {
    pub drive: UsbDrive,
    pub tracks: usize,
    pub crates: usize,
    pub copied: usize,
    pub unchanged: usize,
    pub kept: usize,
    pub failed: Vec<(String, String)>,
    pub missing: usize,
    pub m3u8: usize,
    pub list_kinds: Vec<UsbList>,
    pub kept_lists: Vec<String>,
    pub copies: Option<PathBuf>,
    pub warnings: Warnings,
    pub earlier: usize,
}

impl UsbDone {
    fn new(shown: &UsbShown, report: &UsbReport) -> Self {
        // Only lists that were actually written or were already right count as on the drive.
        let written = |list: UsbList| match list {
            UsbList::Serato => report
                .lists_written
                .iter()
                .any(|path| path.to_ascii_lowercase().starts_with("_serato_/subcrates/")),
            _ => report.lists_written.iter().any(|path| path_of(list, path)),
        };
        let list_kinds: Vec<UsbList> = shown
            .lists
            .options()
            .into_iter()
            .filter(|list| written(*list))
            .collect();
        let m3u8 = report
            .lists_written
            .iter()
            .filter(|path| {
                let lower = path.replace('\\', "/").to_ascii_lowercase();
                lower.starts_with("slktr/playlists/") && lower.ends_with(".m3u8")
            })
            .count();
        Self {
            drive: shown.drive.clone(),
            tracks: shown.ready,
            crates: shown.playlists,
            copied: report.copied,
            unchanged: report.unchanged,
            kept: report.kept,
            failed: report.failed.clone(),
            missing: shown.missing_total(),
            m3u8,
            list_kinds,
            kept_lists: report.kept_lists.clone(),
            copies: report.copies.clone(),
            warnings: report.warnings.clone(),
            earlier: shown.earlier,
        }
    }

    pub fn wrote(&self, list: UsbList) -> bool {
        self.list_kinds.contains(&list)
    }
}

/// The USB page of the EXPORT tab.
pub(crate) struct UsbSetup {
    pub drives: DriveList,
    /// Whether the drives were asked for since the window opened.
    pub searched: bool,
    /// The root of the chosen drive.
    pub drive: Option<PathBuf>,
    pub lists: UsbLists,
    pub plan: UsbPlanState,
    /// The user agreed to replace the lists that another program changed on the drive.
    pub replace_lists: bool,
    /// The user agreed to replace the copies on the drive that another program changed.
    pub replace_tracks: bool,
    pub page: UsbPage,
    /// GO ON: copy as soon as the new check is ready.
    pub resume: bool,
    /// The drive the stopped run was on. Another drive at the same letter is not it.
    pub expected_id: Option<String>,
    pub progress: UsbProgress,
    pub done: Option<UsbDone>,
    pub stopped: Option<UsbStopped>,
    /// An amber line in the footer, such as why COPY does nothing right now.
    pub notice: Option<String>,
    /// The library worker was busy. The check runs again when it is free.
    pub retry_plan: bool,
    pub scroll: ScrollBarState,
    revision: u64,
}

impl UsbSetup {
    pub fn new() -> Self {
        Self {
            drives: DriveList::Ready(Vec::new()),
            searched: false,
            drive: None,
            lists: UsbLists::DEFAULT,
            plan: UsbPlanState::Waiting,
            replace_lists: false,
            replace_tracks: false,
            page: UsbPage::Main,
            resume: false,
            expected_id: None,
            progress: UsbProgress::default(),
            done: None,
            stopped: None,
            notice: None,
            retry_plan: false,
            scroll: ScrollBarState::new(),
            revision: 0,
        }
    }

    pub fn drive_list(&self) -> &[UsbDrive] {
        match &self.drives {
            DriveList::Ready(drives) => drives,
            _ => &[],
        }
    }

    pub fn selected_drive(&self) -> Option<&UsbDrive> {
        let root = self.drive.as_ref()?;
        self.drive_list().iter().find(|drive| drive.root == *root)
    }

    pub fn closed(&mut self) {
        self.page = UsbPage::Main;
        self.resume = false;
        self.notice = None;
        self.retry_plan = false;
        self.done = None;
        self.stopped = None;
        self.expected_id = None;
        self.replace_lists = false;
        self.replace_tracks = false;
        self.progress = UsbProgress::default();
    }

    pub fn ready(&self) -> Option<&UsbReady> {
        match &self.plan {
            UsbPlanState::Ready(ready) => Some(ready),
            _ => None,
        }
    }
}

/// How far a USB check or copy is, written by its thread.
#[derive(Default)]
pub(crate) struct UsbLive {
    step: AtomicUsize,
    done: AtomicUsize,
    total: AtomicUsize,
    bytes: AtomicU64,
    all_bytes: AtomicU64,
    name: Mutex<String>,
}

impl UsbLive {
    fn reset(&self) {
        self.step.store(0, Ordering::Relaxed);
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        self.bytes.store(0, Ordering::Relaxed);
        self.all_bytes.store(0, Ordering::Relaxed);
        if let Ok(mut name) = self.name.lock() {
            name.clear();
        }
    }

    pub(crate) fn apply(&self, progress: &UsbProgress) {
        self.step.store(progress.step as usize, Ordering::Relaxed);
        self.done.store(progress.done, Ordering::Relaxed);
        self.total.store(progress.total, Ordering::Relaxed);
        self.bytes.store(progress.bytes, Ordering::Relaxed);
        self.all_bytes.store(progress.all_bytes, Ordering::Relaxed);
        if let Ok(mut name) = self.name.lock() {
            name.clone_from(&progress.name);
        }
    }

    pub fn snapshot(&self) -> UsbProgress {
        let step = match self.step.load(Ordering::Relaxed) {
            1 => usb_export::UsbStep::Music,
            2 => usb_export::UsbStep::Lists,
            _ => usb_export::UsbStep::Checking,
        };
        let name = self
            .name
            .lock()
            .map(|name| name.clone())
            .unwrap_or_default();
        UsbProgress {
            step,
            done: self.done.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
            all_bytes: self.all_bytes.load(Ordering::Relaxed),
            name,
        }
    }
}

/// What the worker sends back after a check.
pub(crate) type UsbPlanned = (u64, UsbLists, Result<Box<UsbPlan>, UsbStop>);

/// What the check thread needs, beside the library.
struct PlanJob {
    revision: u64,
    chosen: Vec<String>,
    drive: UsbDrive,
    options: UsbOptions,
    lists: UsbLists,
    identity: Option<Identity>,
}

/// Made-up or real: how the drive says which one it is.
pub(crate) type Identity = Arc<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// The chosen names, to remember them on the drive.
impl Setup {
    pub fn chosen_names(&self) -> Vec<String> {
        self.chosen
            .iter()
            .map(|id| match id {
                super::CrateId::Crate(name) => name.clone(),
                super::CrateId::Imported(id) => format!("imported:{id}"),
            })
            .collect()
    }
}

// ── The window side ───────────────────────────────────────────────────────────────────────

impl State {
    /// COMPUTER or USB DRIVE on the EXPORT tab.
    pub(crate) fn set_export_to(&mut self, to: ExportTo) {
        if self.transfer.export.to == to {
            return;
        }
        self.transfer.export.to = to;
        self.transfer.export.notice = None;
        let usb = &mut self.transfer.usb;
        usb.notice = None;
        usb.replace_lists = false;
        usb.replace_tracks = false;
        usb.expected_id = None;
        usb.page = UsbPage::Main;
        if matches!(self.transfer.view, View::UsbList(_)) {
            self.transfer.view = View::Page;
        }
        if to == ExportTo::Usb && !self.transfer.usb.searched {
            self.usb_refresh_drives();
        } else {
            self.plan_export_again();
        }
    }

    /// First entry into USB DRIVE, and SEARCH AGAIN.
    pub(crate) fn usb_refresh_drives(&mut self) {
        if self.transfer.usb_drives_rx.is_some() {
            return;
        }
        let made_up = self.transfer.usb_drives.clone();
        let transfer = &mut self.transfer;
        transfer.usb.searched = true;
        transfer.usb.drives = DriveList::Loading;
        transfer.usb.notice = None;
        if let Some(result) = made_up {
            transfer.usb.drives = match result {
                Ok(drives) => DriveList::Ready(drives),
                Err(error) => DriveList::Failed(error),
            };
            self.usb_drives_arrived();
            return;
        }
        if cfg!(test) || rune::is_headless() {
            // A test or a snapshot never asks the real computer for its drives.
            transfer.usb.drives = DriveList::Ready(Vec::new());
            self.usb_drives_arrived();
            return;
        }
        let (send, receive) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("slktr-usb-drives".into())
            .spawn(move || {
                let _ = send.send(usb_export::drives());
            });
        match spawned {
            Ok(_) => transfer.usb_drives_rx = Some(receive),
            Err(error) => transfer.usb.drives = DriveList::Failed(error.to_string()),
        }
    }

    pub(crate) fn usb_drives_result(&mut self, result: Result<Vec<usb_export::UsbDrive>, String>) {
        self.transfer.usb.drives = match result {
            Ok(drives) => DriveList::Ready(drives),
            Err(error) => DriveList::Failed(error),
        };
        self.usb_drives_arrived();
    }

    fn usb_drives_arrived(&mut self) {
        let usb = &mut self.transfer.usb;
        if let DriveList::Ready(drives) = &usb.drives {
            let still_there = usb
                .drive
                .as_ref()
                .is_some_and(|root| drives.iter().any(|drive| drive.root == *root));
            if !still_there {
                usb.drive = drives.first().map(|drive| drive.root.clone());
                usb.replace_lists = false;
                usb.replace_tracks = false;
                usb.expected_id = None;
            }
        }
        self.usb_plan_again();
    }

    /// Works the numbers out again. Writes nothing.
    pub(crate) fn usb_plan_again(&mut self) {
        let resume = self.transfer.usb.resume;
        let revision = {
            let usb = &mut self.transfer.usb;
            usb.revision = usb.revision.wrapping_add(1);
            usb.retry_plan = false;
            usb.notice = None;
            usb.revision
        };
        self.transfer.usb.plan = UsbPlanState::Waiting;
        // A computer export that was asked for before the switch is not needed.
        self.transfer
            .wants
            .retain(|want| *want != super::Want::Plan);
        if self.transfer.export.to != ExportTo::Usb {
            if resume {
                self.usb_stop_resume(UsbStop::Failed(
                    "The export is no longer a USB export.".into(),
                ));
            }
            return;
        }
        if self.transfer.export.nothing_chosen() {
            if resume {
                self.usb_stop_resume(UsbStop::Failed("Choose at least one crate.".into()));
            }
            return;
        }
        let Some(drive) = self.transfer.usb.selected_drive().cloned() else {
            if resume {
                self.usb_stop_resume(UsbStop::Removed);
            }
            return;
        };
        let selection = self.transfer.export.selection();
        let chosen = self.transfer.export.chosen_names();
        let options = UsbOptions {
            lists: self.transfer.usb.lists.options(),
            replace_lists: self.transfer.usb.replace_lists,
            replace_tracks: self.transfer.usb.replace_tracks,
        };
        let lists = self.transfer.usb.lists;
        let identity = self.transfer.usb_identity.clone();
        self.transfer_job(|state| {
            state.start_library_read(
                TextKey::JobPlanningUsb,
                move |db| export_library(db, "SLKTR", &selection, &|| false),
                move |state, result| {
                    if state.transfer.usb.revision != revision {
                        return;
                    }
                    match result {
                        Err(error) => {
                            if state.transfer.usb.resume {
                                state.usb_stop_resume(UsbStop::Failed(error));
                            } else {
                                state.transfer.usb.plan = UsbPlanState::Failed(error);
                            }
                        }
                        Ok(exchange) => state.spawn_usb_plan(
                            exchange,
                            PlanJob {
                                revision,
                                chosen,
                                drive,
                                options,
                                lists,
                                identity,
                            },
                        ),
                    }
                },
            )
        });
    }

    fn spawn_usb_plan(&mut self, exchange: LibraryExchange, job: PlanJob) {
        let (send, receive) = std::sync::mpsc::channel();
        let cancel = self.transfer.cancel.clone();
        let live = self.transfer.usb_live.clone();
        let spawned = std::thread::Builder::new()
            .name("slktr-usb-plan".into())
            .spawn(move || {
                live.reset();
                let cancelled = || cancel.load(Ordering::Relaxed);
                let mut progress = |step: UsbProgress| live.apply(&step);
                let PlanJob {
                    revision,
                    chosen,
                    drive,
                    options,
                    lists,
                    identity,
                } = job;
                let result = match identity {
                    Some(id) => usb_export::plan_with(
                        exchange,
                        &chosen,
                        &drive,
                        &options,
                        &mut progress,
                        &cancelled,
                        id.as_ref(),
                    ),
                    None => usb_export::plan(
                        exchange,
                        &chosen,
                        &drive,
                        &options,
                        &mut progress,
                        &cancelled,
                    ),
                };
                let _ = send.send((revision, lists, result.map(Box::new)));
            });
        match spawned {
            Ok(_) => self.transfer.usb_plan_rx = Some(receive),
            Err(error) => {
                if self.transfer.usb.resume {
                    self.usb_stop_resume(UsbStop::Failed(error.to_string()));
                } else {
                    self.transfer.usb.plan = UsbPlanState::Failed(error.to_string());
                }
            }
        }
    }

    /// GO ON could not check or copy. The stopped page stays, and GO ON works again.
    pub(crate) fn usb_stop_resume(&mut self, stop: UsbStop) {
        let usb = &mut self.transfer.usb;
        usb.resume = false;
        usb.plan = UsbPlanState::Waiting;
        let drive = usb
            .selected_drive()
            .cloned()
            .or_else(|| usb.stopped.as_ref().map(|old| old.drive.clone()));
        let Some(drive) = drive else {
            return;
        };
        let (copied, total) = usb
            .stopped
            .as_ref()
            .map_or((0, 0), |old| (old.copied, old.total));
        let stopped = UsbStopped {
            drive,
            stop,
            copied,
            total,
        };
        usb.stopped = Some(stopped.clone());
        self.transfer.view = View::UsbStopped(Box::new(stopped));
    }

    /// A check came back.
    pub(crate) fn usb_plan_arrived(
        &mut self,
        revision: u64,
        lists: UsbLists,
        result: Result<Box<UsbPlan>, UsbStop>,
    ) {
        let usb = &mut self.transfer.usb;
        if usb.revision != revision {
            return;
        }
        let resume = usb.resume;
        usb.resume = false;
        match result {
            Ok(plan) => {
                let shown = UsbShown::of(&plan, lists);
                if resume {
                    let same = usb
                        .expected_id
                        .as_deref()
                        .is_some_and(|expected| expected == shown.drive_id);
                    if !same {
                        // Another drive took the letter. The check wrote nothing to it.
                        usb.plan = UsbPlanState::Waiting;
                        let (copied, total) = usb
                            .stopped
                            .as_ref()
                            .map_or((0, 0), |old| (old.copied, old.total));
                        let stopped = UsbStopped {
                            drive: shown.drive.clone(),
                            stop: UsbStop::OtherDrive,
                            copied,
                            total,
                        };
                        usb.stopped = Some(stopped.clone());
                        self.transfer.view = View::UsbStopped(Box::new(stopped));
                        return;
                    }
                    if !shown.fits {
                        usb.plan = UsbPlanState::Waiting;
                        let (copied, total) = usb
                            .stopped
                            .as_ref()
                            .map_or((0, shown.new), |old| (old.copied, old.total));
                        let stopped = UsbStopped {
                            drive: shown.drive.clone(),
                            stop: UsbStop::Full,
                            copied,
                            total,
                        };
                        usb.stopped = Some(stopped.clone());
                        self.transfer.view = View::UsbStopped(Box::new(stopped));
                        return;
                    }
                    usb.plan = UsbPlanState::Ready(Box::new(UsbReady {
                        shown,
                        plan: Some(plan),
                        staged: false,
                    }));
                    self.start_usb_run();
                } else {
                    usb.plan = UsbPlanState::Ready(Box::new(UsbReady {
                        shown,
                        plan: Some(plan),
                        staged: false,
                    }));
                }
            }
            Err(stop) => {
                usb.plan = UsbPlanState::Waiting;
                if resume && usb.expected_id.is_some() {
                    let Some(drive) = usb.selected_drive().cloned() else {
                        return;
                    };
                    let (copied, total) = usb
                        .stopped
                        .as_ref()
                        .map_or((0, 0), |old| (old.copied, old.total));
                    let stopped = UsbStopped {
                        drive,
                        stop,
                        copied,
                        total,
                    };
                    usb.stopped = Some(stopped.clone());
                    self.transfer.view = View::UsbStopped(Box::new(stopped));
                } else {
                    usb.plan = UsbPlanState::Failed(stop.text());
                }
            }
        }
    }

    /// COPY TO. Starts the copy for the plan the user sees.
    pub(crate) fn confirm_usb_copy(&mut self) {
        let usb = &self.transfer.usb;
        let Some(ready) = usb.ready() else {
            return;
        };
        if ready.plan.is_none() || !ready.shown.fits {
            return;
        }
        // The copy uses the plan it already has and does not touch the library database, so it
        // does not wait for a library job.
        self.start_usb_run();
    }

    fn start_usb_run(&mut self) {
        let backups = self
            .library_file()
            .ok()
            .and_then(|file| Some(file.parent()?.join("backups")));
        let Some(backups) = backups else {
            let usb = &mut self.transfer.usb;
            let shown = usb.ready().map(|ready| ready.shown.clone());
            if let Some(shown) = shown {
                usb.expected_id = Some(shown.drive_id.clone());
                let stopped = UsbStopped {
                    drive: shown.drive.clone(),
                    stop: UsbStop::Failed("The library is not available.".into()),
                    copied: 0,
                    total: shown.new,
                };
                usb.stopped = Some(stopped.clone());
                self.transfer.view = View::UsbStopped(Box::new(stopped));
            }
            return;
        };
        self.transfer.new_run();
        let plan = {
            let usb = &mut self.transfer.usb;
            let UsbPlanState::Ready(ready) = &mut usb.plan else {
                return;
            };
            let Some(plan) = ready.plan.take() else {
                return;
            };
            plan
        };
        let identity = self.transfer.usb_identity.clone();
        let cancel = self.transfer.cancel.clone();
        let live = self.transfer.usb_live.clone();
        let (send, receive) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("slktr-usb-copy".into())
            .spawn(move || {
                live.reset();
                let cancelled = || cancel.load(Ordering::Relaxed);
                let mut progress = |step: UsbProgress| live.apply(&step);
                let report = match identity {
                    Some(id) => usb_export::run_with(
                        &plan,
                        &backups,
                        &mut progress,
                        &cancelled,
                        id.as_ref(),
                    ),
                    None => usb_export::run(&plan, &backups, &mut progress, &cancelled),
                };
                let _ = send.send(report);
            });
        match spawned {
            Ok(_) => {
                let usb = &mut self.transfer.usb;
                usb.progress = UsbProgress::default();
                usb.expected_id = None;
                usb.done = None;
                usb.stopped = None;
                usb.notice = None;
                self.transfer.usb_run_rx = Some(receive);
                self.transfer.view = View::UsbCopying;
            }
            Err(error) => {
                let usb = &mut self.transfer.usb;
                let shown = usb.ready().map(|ready| ready.shown.clone());
                usb.plan = UsbPlanState::Waiting;
                if let Some(shown) = shown {
                    usb.expected_id = Some(shown.drive_id.clone());
                    let stopped = UsbStopped {
                        drive: shown.drive.clone(),
                        stop: UsbStop::Failed(error.to_string()),
                        copied: 0,
                        total: shown.new,
                    };
                    usb.stopped = Some(stopped.clone());
                    self.transfer.view = View::UsbStopped(Box::new(stopped));
                }
            }
        }
    }

    /// The copy thread sent its report.
    pub(crate) fn usb_run_ended(&mut self, report: UsbReport) {
        let shown = match &self.transfer.usb.plan {
            UsbPlanState::Ready(ready) => ready.shown.clone(),
            _ => return,
        };
        match report.stopped.clone() {
            Some(stop) => {
                let stopped = UsbStopped {
                    drive: shown.drive.clone(),
                    stop,
                    copied: report.copied,
                    total: shown.new,
                };
                let usb = &mut self.transfer.usb;
                usb.expected_id = Some(shown.drive_id.clone());
                usb.stopped = Some(stopped.clone());
                self.transfer.view = View::UsbStopped(Box::new(stopped));
                self.tell_when_hidden(TextKey::TransferCopyStoppedStatus);
            }
            None => {
                let done = UsbDone::new(&shown, &report);
                let usb = &mut self.transfer.usb;
                usb.done = Some(done.clone());
                usb.stopped = None;
                usb.expected_id = None;
                self.transfer.view = View::UsbDone(Box::new(done));
                self.tell_when_hidden(TextKey::TransferCopyCompleteStatus);
            }
        }
    }

    /// GO ON after a stopped copy: checks again, then copies the rest.
    pub(crate) fn go_on_usb(&mut self) {
        let usb = &self.transfer.usb;
        // Only a real stopped run can go on. A made-up snapshot has no drive ID to match, and two
        // quick clicks on GO ON wait for the first one.
        if usb.resume || usb.expected_id.is_none() {
            return;
        }
        if usb.selected_drive().is_none() {
            let usb = &mut self.transfer.usb;
            if let Some(mut stopped) = usb.stopped.clone() {
                stopped.stop = UsbStop::Removed;
                usb.stopped = Some(stopped.clone());
                self.transfer.view = View::UsbStopped(Box::new(stopped));
            }
            return;
        }
        // CANCEL set the flag that the check and the copy read. GO ON begins a new run.
        self.transfer.new_run();
        let usb = &mut self.transfer.usb;
        usb.resume = true;
        usb.notice = None;
        self.usb_plan_again();
    }

    /// KEEP THEM or REPLACE for the lists another program changed on the drive.
    pub(crate) fn resolve_usb_replace_lists(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| *ask == PendingModal::ReplaceUsbLists);
        if asked.is_none() {
            return;
        }
        self.transfer.usb.replace_lists = confirmed;
        if confirmed {
            self.usb_plan_again();
        }
    }

    pub(crate) fn keep_usb_lists(&mut self) {
        if self.transfer.usb.replace_lists {
            self.transfer.usb.replace_lists = false;
            self.usb_plan_again();
        }
    }

    /// REPLACE on the lists another program changed. The question comes first.
    pub(crate) fn ask_usb_replace_lists(&mut self) {
        if !self.transfer.usb.replace_lists {
            self.transfer.usb.replace_lists = true;
            self.ask(PendingModal::ReplaceUsbLists);
        }
    }

    /// REPLACE on the copies another program changed. The question comes first.
    pub(crate) fn ask_usb_replace_tracks(&mut self) {
        if !self.transfer.usb.replace_tracks {
            self.transfer.usb.replace_tracks = true;
            self.ask(PendingModal::ReplaceUsbTracks);
        }
    }

    pub(crate) fn keep_usb_tracks(&mut self) {
        if self.transfer.usb.replace_tracks {
            self.transfer.usb.replace_tracks = false;
            self.usb_back();
            self.usb_plan_again();
        }
    }

    /// The copies of the lists that SLKTR replaced on the drive.
    pub(crate) fn open_usb_copies(&mut self) {
        let View::UsbDone(done) = &self.transfer.view else {
            return;
        };
        let Some(copies) = done.copies.clone() else {
            return;
        };
        if let Err(error) = crate::recording::export::show_folder(&copies) {
            self.status = say::MessageCouldNotOpenTheFolder {
                error: reason(&error),
            }
            .say();
        }
    }

    /// KEEP THEM or REPLACE for the copies another program changed on the drive.
    pub(crate) fn resolve_usb_replace_tracks(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| *ask == PendingModal::ReplaceUsbTracks);
        if asked.is_none() {
            return;
        }
        let usb = &mut self.transfer.usb;
        usb.replace_tracks = confirmed;
        if confirmed {
            usb.page = UsbPage::Main;
            if matches!(self.transfer.view, View::UsbList(_)) {
                self.transfer.view = View::Page;
            }
            self.usb_plan_again();
        }
    }

    pub(crate) fn usb_select_drive(&mut self, root: PathBuf) {
        let usb = &mut self.transfer.usb;
        if usb.drive.as_ref() == Some(&root) {
            return;
        }
        usb.drive = Some(root);
        usb.replace_lists = false;
        usb.replace_tracks = false;
        usb.expected_id = None;
        usb.page = UsbPage::Main;
        if matches!(self.transfer.view, View::UsbList(_)) {
            self.transfer.view = View::Page;
        }
        self.usb_plan_again();
    }

    pub(crate) fn toggle_usb_list(&mut self, list: UsbList) {
        if self
            .transfer
            .usb
            .ready()
            .is_some_and(|r| r.shown.blocks(list))
        {
            return;
        }
        let lists = &mut self.transfer.usb.lists;
        match list {
            UsbList::Rekordbox => lists.rekordbox ^= true,
            UsbList::Serato => lists.serato ^= true,
            UsbList::EngineDj => lists.engine_dj ^= true,
        }
        self.transfer.usb.replace_lists = false;
        self.usb_plan_again();
    }

    pub(crate) fn usb_show_page(&mut self, page: UsbPage) {
        self.transfer.usb.page = page;
        self.transfer.usb.scroll = ScrollBarState::new();
        if page == UsbPage::Main {
            self.transfer.view = View::Page;
        } else {
            self.transfer.view = View::UsbList(page);
        }
    }

    pub(crate) fn usb_back(&mut self) {
        self.transfer.usb.page = UsbPage::Main;
        self.transfer.view = View::Page;
    }

    pub(crate) fn open_usb_folder(&mut self) {
        let View::UsbDone(done) = &self.transfer.view else {
            return;
        };
        let made = done.drive.root.join("SLKTR");
        let folder = if made.is_dir() {
            made
        } else {
            done.drive.root.clone()
        };
        if let Err(error) = crate::recording::export::show_folder(&folder) {
            self.status = say::MessageCouldNotOpenTheFolder {
                error: reason(&error),
            }
            .say();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_core::exchange::Warnings;

    fn shown(lists: UsbLists) -> UsbShown {
        UsbShown {
            drive: UsbDrive {
                root: PathBuf::from(r"E:\"),
                id: "made-up".into(),
                label: "STICK".into(),
                format: "exFAT".into(),
                free: 1_000_000,
                size: 2_000_000,
                removable: true,
            },
            drive_id: "made-up".into(),
            free: 1_000_000,
            new: 2,
            unchanged: 1,
            changed: 0,
            renamed: 0,
            newer: 0,
            missing: 0,
            too_large: 0,
            ready: 3,
            total: 3,
            playlists: 2,
            changed_lists: Vec::new(),
            left_out: Vec::new(),
            has_pioneer: false,
            earlier: 0,
            needed: 0,
            fits: true,
            warnings: Warnings::default(),
            rows_new: Vec::new(),
            rows_unchanged: Vec::new(),
            rows_changed: Vec::new(),
            rows_names: Vec::new(),
            rows_newer: Vec::new(),
            rows_missing: Vec::new(),
            lists,
        }
    }

    /// COPY COMPLETE counts only the lists that were really written or were already right.
    #[test]
    fn a_done_page_counts_only_the_lists_that_were_written() {
        let mut lists = UsbLists::DEFAULT;
        lists.serato = true;
        let shown = shown(lists);
        let report = UsbReport {
            copied: 2,
            unchanged: 1,
            lists: 3,
            lists_written: vec![
                "SLKTR/Playlists/A.m3u8".into(),
                "SLKTR/Playlists/B.m3u8".into(),
                "_Serato_/Subcrates/One.crate".into(),
            ],
            // Rekordbox XML was kept, and one Serato crate. Only the written ones count.
            kept_lists: vec![
                "SLKTR/rekordbox.xml".into(),
                "_Serato_/Subcrates/Two.crate".into(),
            ],
            ..UsbReport::default()
        };
        let done = UsbDone::new(&shown, &report);
        assert_eq!(done.m3u8, 2);
        assert!(!done.wrote(UsbList::Rekordbox), "kept, not written");
        assert!(done.wrote(UsbList::Serato), "one crate was written");
        // A run that stopped before the lists were reached shows no lists at all.
        let stopped = UsbReport {
            stopped: Some(UsbStop::Cancelled),
            ..UsbReport::default()
        };
        let done = UsbDone::new(&shown, &stopped);
        assert_eq!(done.m3u8, 0);
        assert!(done.list_kinds.is_empty());
    }
}

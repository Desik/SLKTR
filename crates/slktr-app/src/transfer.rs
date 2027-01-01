//! The IMPORT AND EXPORT window: other programs' libraries come in, and SLKTR's own goes out.
//!
//! Three kinds of threads do the work. The library worker reads and writes `library.db`, one short
//! job at a time. A thread of its own looks for libraries, and another one reads a source or writes
//! an export, because those can take minutes. [`State::poll_transfer`] carries the results from one
//! step to the next. What waits for the library worker is in [`Transfer::wants`].
//!
//! While something runs, [`Transfer::running`] keeps every other library job from starting, also
//! when the window is hidden.

use super::*;
use library_io::Checked;
use rune::FileDialogOptions;
use slktr_core::backup::local_now;
use slktr_core::exchange::detect::{Detection, Places, TIME_LIMIT, check_sources, detect};
use slktr_core::exchange::{
    ExchangeFormat, ExportReport, ExportSelection, ExportTarget, ImportMode, ImportOptions,
    ImportPreview, ImportSummary, LibraryExchange, MarkOutcome, MarkPlan, MarkResult,
    RecordedSource, RemovalBlock, SourceStatus, TrackAction, TrackChange, Volume, Warnings,
    apply_import, export_library, library_hosts, plan_export, plan_marks, preview_import,
    read_for_import, recognize, recorded_sources, run_export, source_key, write_file_marks,
};
use slktr_core::i18n::TextKey;
use slktr_core::i18n::reason;
use slktr_core::i18n::tr;
use slktr_core::say;
use slktr_ui::scrollbar::ScrollBarState;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Mutex, PoisonError};

#[cfg(debug_assertions)]
mod staging;
pub(crate) mod usb;
pub(crate) mod words;

use slktr_core::usb_export::{UsbDrive, UsbReport, UsbStop};
use usb::{DriveList, ExportTo, Identity, UsbDone, UsbLive, UsbPlanState, UsbSetup, UsbStopped};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    Import,
    Export,
}

#[derive(Debug)]
pub(crate) enum View {
    /// The page of [`Transfer::tab`].
    Page,
    Reading,
    Review,
    /// Tracks behind a number of the review.
    Tracks(Listing),
    Notes,
    Importing,
    Imported(Box<Imported>),
    Exporting,
    Exported(Box<Exported>),
    /// A list behind a number of CHECK on the USB page.
    UsbList(usb::UsbPage),
    UsbCopying,
    UsbDone(Box<UsbDone>),
    UsbStopped(Box<UsbStopped>),
    Failed(Failure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListKind {
    New,
    Updated,
    Unchanged,
    Duplicates,
    Missing,
    Unsupported,
    OwnEdits,
    /// What a Mirror removes, and what stays although the source no longer has it.
    Gone,
}

#[derive(Debug)]
pub(crate) struct Listing {
    pub kind: ListKind,
    /// Positions in [`Review::changes`].
    pub rows: Vec<usize>,
}

#[derive(Debug)]
pub(crate) struct Failure {
    pub tab: Tab,
    pub reason: String,
}

/// A library of another program.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Source {
    pub format: ExchangeFormat,
    pub path: PathBuf,
    /// Unix milliseconds. Known once it was read.
    pub modified: Option<u64>,
}

/// What the user picked to read.
#[derive(Clone, Debug)]
enum Pick {
    Source(Source),
    /// From a file dialog. The format is not known yet.
    Path(PathBuf),
}

/// What an import would do, in the parts the window shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Review {
    pub mode: ImportMode,
    pub summary: ImportSummary,
    pub changes: Vec<TrackChange>,
    pub warnings: Warnings,
    pub block: Option<RemovalBlock>,
    /// The removal needs a second question.
    pub large: bool,
    pub hosts: Vec<String>,
    /// False when a part of the source could not be read, which rules out a Mirror.
    pub complete: bool,
}

impl Review {
    fn of(preview: &ImportPreview) -> Self {
        Self {
            mode: preview.mode(),
            summary: preview.summary().clone(),
            changes: preview.changes().to_vec(),
            warnings: preview.warnings().clone(),
            block: preview.removal_block(),
            large: preview.large_removal(),
            hosts: preview.network_hosts().to_vec(),
            complete: preview.exchange().complete,
        }
    }

    pub fn removes(&self) -> bool {
        let summary = &self.summary;
        self.mode == ImportMode::Mirror
            && summary.removed + summary.entries_removed + summary.playlists_removed > 0
    }
}

/// The source that is being read or reviewed.
pub(crate) struct Import {
    pick: Pick,
    pub source: Option<Source>,
    exchange: Option<Arc<LibraryExchange>>,
    pub mode: ImportMode,
    /// The network computers this source needs permission for, with their number of tracks.
    pub network: Option<(Vec<String>, usize)>,
    pub open_network: bool,
    /// RE-IMPORT: goes on without the review if there is nothing to ask.
    one_click: bool,
    pub review: Option<Review>,
    /// The numbers belong to an older choice, and new ones are on their way.
    pub checking: bool,
    /// The user agreed to a large removal.
    agreed: bool,
    pub notice: Option<Notice>,
}

/// Short amber lines above the buttons.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Notice {
    LibraryChanged,
    ExportChanged,
    /// Words of the core, such as why a file is no library.
    Text(String),
}

#[derive(Debug)]
pub(crate) struct Imported {
    pub mode: ImportMode,
    pub summary: ImportSummary,
    pub warnings: Warnings,
    /// The local time of the backup.
    pub saved: String,
}

// ── Export ────────────────────────────────────────────────────────────────────────────────

/// One line of CHOOSE CRATES.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CrateId {
    Crate(String),
    Imported(String),
}

pub(crate) struct Setup {
    /// COMPUTER or USB DRIVE.
    pub to: ExportTo,
    pub everything: bool,
    pub chosen: BTreeSet<CrateId>,
    pub format: ExchangeFormat,
    paths: [Option<PathBuf>; ExportTarget::FORMATS.len()],
    pub relative: bool,
    /// Never remembered: it changes music files.
    pub cues: bool,
    pub plan: Plan,
    /// Goes up with every choice, so an older plan is known.
    revision: u64,
    pub notice: Option<Notice>,
}

#[derive(Debug)]
pub(crate) enum Plan {
    Waiting,
    Ready(Box<Planned>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Planned {
    pub report: ExportReport,
    pub replaces: Vec<String>,
    pub cues: Option<CueCounts>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CueCounts {
    pub files: usize,
    pub unsupported: BTreeMap<String, usize>,
    pub on_deck: usize,
    pub missing: usize,
}

impl CueCounts {
    fn of(plan: &MarkPlan) -> Self {
        Self {
            files: plan.ready.len(),
            unsupported: plan.unsupported.clone(),
            on_deck: plan.on_deck,
            missing: plan.missing,
        }
    }

    fn left_alone(&self) -> usize {
        self.unsupported.values().sum::<usize>() + self.on_deck + self.missing
    }
}

#[derive(Debug)]
pub(crate) struct Exported {
    pub report: ExportReport,
    pub format: ExchangeFormat,
    pub cues: Option<CueCounts>,
    pub outcomes: Vec<MarkOutcome>,
    /// The user stopped the writing of cues.
    pub stopped: bool,
}

impl Exported {
    /// Written, up to date, and not changed for any reason.
    pub fn counts(&self) -> [usize; 3] {
        let mut counts = [0, 0, self.cues.as_ref().map_or(0, CueCounts::left_alone)];
        for outcome in &self.outcomes {
            counts[match outcome.result {
                MarkResult::Written { .. } => 0,
                MarkResult::UpToDate => 1,
                MarkResult::NotChanged(_) => 2,
            }] += 1;
        }
        counts
    }

    /// The folder that OPEN FOLDER shows.
    fn folder(&self) -> &Path {
        let path = &self.report.path;
        match self.format.export_extension() {
            Some(_) => path.parent().unwrap_or(path),
            None => path,
        }
    }
}

impl Setup {
    fn new() -> Self {
        Self {
            to: ExportTo::Computer,
            everything: true,
            chosen: BTreeSet::new(),
            format: ExchangeFormat::Rekordbox,
            paths: Default::default(),
            relative: false,
            cues: false,
            plan: Plan::Waiting,
            revision: 0,
            notice: None,
        }
    }

    fn slot(&self) -> usize {
        ExportTarget::FORMATS
            .iter()
            .position(|format| *format == self.format)
            .unwrap_or(0)
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.paths[self.slot()].as_ref()
    }

    fn target(&self) -> Option<ExportTarget> {
        Some(ExportTarget {
            format: self.format,
            path: self.path()?.clone(),
            relative: self.relative,
        })
    }

    fn selection(&self) -> ExportSelection {
        if self.everything {
            return ExportSelection::Everything;
        }
        let (mut crates, mut imported) = (Vec::new(), Vec::new());
        for id in &self.chosen {
            match id {
                CrateId::Crate(name) => crates.push(name.clone()),
                CrateId::Imported(id) => imported.push(id.clone()),
            }
        }
        ExportSelection::Crates { crates, imported }
    }

    pub fn planned(&self) -> Option<&Planned> {
        match &self.plan {
            Plan::Ready(planned) => Some(planned),
            _ => None,
        }
    }

    pub fn nothing_chosen(&self) -> bool {
        !self.everything && self.chosen.is_empty()
    }

    pub fn has_cues(&self) -> bool {
        self.cues && self.format == ExchangeFormat::Serato
    }
}

/// Imported music files that wait for their analysis.
type NewFiles = Vec<(PathBuf, FileFingerprint)>;

/// Where an export goes when the user chose nothing yet.
fn first_path(format: ExchangeFormat, places: Option<&Places>) -> Option<PathBuf> {
    let music = match places {
        Some(places) => places.music.clone(),
        // A test or a snapshot must not look at the real computer.
        None if cfg!(test) || rune::is_headless() => return None,
        None => std::env::home_dir()?.join("Music"),
    };
    Some(music.join(match format {
        ExchangeFormat::Serato => "_Serato_",
        ExchangeFormat::Traktor => "SLKTR.nml",
        ExchangeFormat::M3u8 => "SLKTR playlists",
        _ => "SLKTR.xml",
    }))
}

// ── Work in progress ──────────────────────────────────────────────────────────────────────

/// How far the current run is, written by its thread.
#[derive(Default)]
pub(crate) struct Progress {
    step: AtomicUsize,
    done: AtomicUsize,
    total: AtomicUsize,
    name: Mutex<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown {
    /// Reading: library, cues, comparing. Exporting: lists, cues.
    pub step: usize,
    pub done: usize,
    pub total: usize,
    pub name: String,
}

impl Progress {
    fn set(&self, step: usize, total: usize) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
        self.step.store(step, Ordering::Relaxed);
    }

    fn shown(&self) -> Shown {
        let total = self.total.load(Ordering::Relaxed);
        Shown {
            step: self.step.load(Ordering::Relaxed),
            done: self.done.load(Ordering::Relaxed).min(total),
            total,
            name: lock(&self.name).clone(),
        }
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Message {
    Read(Result<(Source, Box<LibraryExchange>), ReadError>),
    Written(Result<ExportReport, String>),
    Cues(MarkOutcome),
    /// The export is over. True when nothing was left out.
    End(bool),
}

enum ReadError {
    /// The chosen file or folder is no library.
    Unknown(String),
    Failed(String),
}

/// Jobs for the library worker, in the order they were asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Want {
    Search,
    Read,
    Compare,
    Apply,
    Plan,
    Export,
}

/// A library that was imported before.
#[derive(Clone, Debug)]
pub(crate) struct Before {
    pub format: ExchangeFormat,
    pub path: PathBuf,
    pub imported: Option<u64>,
    /// `None` while it is checked.
    pub status: Option<SourceStatus>,
    /// The USB drive it is at home on.
    pub volume: Option<Volume>,
}

impl Before {
    fn of(source: RecordedSource, status: Option<SourceStatus>) -> Self {
        Self {
            format: source.format,
            path: source.path,
            imported: source.imported_unix_ms,
            status,
            volume: source.volume,
        }
    }

    /// The same source, also when its drive has another letter now. Another USB drive at the same
    /// letter is another source.
    fn is(&self, format: ExchangeFormat, path: &Path, volume: Option<&Volume>) -> bool {
        self.format == format
            && source_key(&self.path, self.volume.as_ref()) == source_key(path, volume)
    }
}

struct Found {
    sources: Vec<Before>,
    detection: Detection,
}

pub(crate) struct Transfer {
    pub tab: Tab,
    pub view: View,
    pub sources: Vec<Before>,
    pub detection: Option<Detection>,
    pub searching: bool,
    pub notice: Option<Notice>,
    pub import: Option<Import>,
    pub export: Setup,
    /// The USB DRIVE page of the EXPORT tab.
    pub usb: UsbSetup,
    pub progress: Arc<Progress>,
    pub usb_live: Arc<UsbLive>,
    /// Made-up drives and drive IDs for tests and snapshots. `None` in the app.
    pub usb_drives: Option<Result<Vec<UsbDrive>, String>>,
    pub usb_identity: Option<Identity>,
    usb_drives_rx: Option<Receiver<Result<Vec<UsbDrive>, String>>>,
    usb_plan_rx: Option<Receiver<usb::UsbPlanned>>,
    usb_run_rx: Option<Receiver<UsbReport>>,
    pub page_scroll: ScrollBarState,
    pub list_scroll: ScrollBarState,
    pub crate_scroll: ScrollBarState,
    /// Made-up places for tests and snapshots.
    pub places: Option<Places>,
    /// The next library job is a step of this window, not of someone else.
    pub calling: bool,
    drawn: Shown,
    wants: Vec<Want>,
    pub(crate) cancel: Arc<AtomicBool>,
    /// Counts the runs, so that a late answer of a cancelled one is known.
    run: u64,
    messages: Option<Receiver<Message>>,
    search: Option<Receiver<Found>>,
    /// The export so far, while cues are still being written.
    finished: Option<Box<Exported>>,
    /// The files on the decks right now, for the thread that writes music files.
    live: Arc<Mutex<Vec<PathBuf>>>,
}

impl Transfer {
    pub fn new() -> Self {
        Self {
            tab: Tab::Import,
            view: View::Page,
            sources: Vec::new(),
            detection: None,
            searching: false,
            notice: None,
            import: None,
            export: Setup::new(),
            usb: UsbSetup::new(),
            progress: Arc::default(),
            usb_live: Arc::default(),
            usb_drives: None,
            usb_identity: None,
            usb_drives_rx: None,
            usb_plan_rx: None,
            usb_run_rx: None,
            page_scroll: ScrollBarState::new(),
            list_scroll: ScrollBarState::new(),
            crate_scroll: ScrollBarState::new(),
            places: None,
            calling: false,
            drawn: Shown::default(),
            wants: Vec::new(),
            cancel: Arc::default(),
            run: 0,
            messages: None,
            search: None,
            finished: None,
            live: Arc::default(),
        }
    }

    /// Whether an import or export is under way. A review waits for the user and does not count.
    pub fn running(&self) -> bool {
        matches!(
            self.view,
            View::Reading | View::Importing | View::Exporting | View::UsbCopying
        )
    }

    /// The bottom line shows a run, or a result that nobody has seen yet.
    pub fn in_footer(&self) -> bool {
        !matches!(self.view, View::Page)
    }

    pub fn shown(&self) -> &Shown {
        &self.drawn
    }

    pub fn cancelling(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn source(&self) -> Option<&Source> {
        self.import.as_ref()?.source.as_ref()
    }

    /// 0 to 100 while music files are read or written. Other steps cannot tell.
    pub fn percent(&self) -> Option<usize> {
        let shown = &self.drawn;
        (shown.step == 1 && shown.total > 0).then(|| shown.done * 100 / shown.total)
    }

    fn want(&mut self, want: Want) {
        if !self.wants.contains(&want) {
            self.wants.push(want);
        }
    }

    fn new_run(&mut self) {
        // An older thread keeps its own flag and stops by itself.
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.progress = Arc::default();
        self.drawn = Shown::default();
        self.messages = None;
        self.run = self.run.wrapping_add(1);
    }

    fn fail(&mut self, tab: Tab, reason: impl Into<String>) {
        self.messages = None;
        self.view = View::Failed(Failure {
            tab,
            reason: reason.into(),
        });
    }

    /// Libraries that were found and not imported before.
    pub fn new_libraries(&self) -> Vec<&slktr_core::exchange::detect::Found> {
        self.detection
            .iter()
            .flat_map(|detection| &detection.found)
            .filter(|found| {
                let volume = found.volume.as_ref();
                let mut before = self.sources.iter();
                !before.any(|before| before.is(found.format, &found.path, volume))
            })
            .collect()
    }
}

// ── The window ────────────────────────────────────────────────────────────────────────────

impl State {
    pub(crate) fn transfer_open(&self) -> bool {
        matches!(self.editor(), Some(Editor::Transfer))
    }

    /// Opens the window on what it is doing, or on a fresh page.
    pub(crate) fn open_transfer(&mut self, tab: Tab) {
        if self.transfer_open() {
            return;
        }
        if self.editor().is_some() {
            self.status = TextKey::SayCloseTheOpenWindowFirst.into();
            return;
        }
        if !self.transfer.in_footer() {
            self.transfer.export.cues = false;
            recording::local_time::refresh();
            self.show_transfer_page(tab);
        }
        self.open_editor(Editor::Transfer);
    }

    /// A fresh page of the open window.
    pub(crate) fn show_transfer_page(&mut self, tab: Tab) {
        let transfer = &mut self.transfer;
        transfer.view = View::Page;
        transfer.tab = tab;
        transfer.import = None;
        transfer.notice = None;
        match tab {
            Tab::Import => self.search_libraries(),
            Tab::Export => {
                transfer.export.notice = None;
                transfer.usb.closed();
                transfer.usb.page = usb::UsbPage::Main;
                if transfer.export.to == ExportTo::Usb && !transfer.usb.searched {
                    self.usb_refresh_drives();
                } else {
                    self.plan_export_again();
                }
            }
        }
    }

    /// The window closed. A run goes on, and everything else was seen.
    pub(crate) fn transfer_window_closed(&mut self) {
        // Asked for anew every time.
        self.transfer.export.cues &= self.transfer.running();
        if !self.transfer.running() {
            self.transfer.new_run();
            self.transfer.wants.clear();
            self.transfer.view = View::Page;
            self.transfer.import = None;
        }
    }

    /// Escape, one step at a time. False when the window itself should close.
    pub(crate) fn transfer_back(&mut self) -> bool {
        let inside =
            self.transfer_open() && matches!(self.transfer.view, View::Tracks(_) | View::Notes);
        if inside {
            self.transfer.view = View::Review;
            return true;
        }
        let in_list = self.transfer_open() && matches!(self.transfer.view, View::UsbList(_));
        if in_list {
            self.usb_back();
        }
        in_list
    }

    /// CANCEL of a review, and DONE.
    pub(crate) fn leave_transfer_view(&mut self) {
        let tab = self.transfer.tab;
        self.transfer.new_run();
        self.transfer.wants.clear();
        self.show_transfer_page(tab);
    }

    pub(crate) fn cancel_transfer(&mut self) {
        match self.transfer.view {
            View::Reading => self.leave_transfer_view(),
            // The thread finishes the file it is at and answers.
            View::Exporting | View::UsbCopying => {
                self.transfer.cancel.store(true, Ordering::Relaxed)
            }
            _ => {}
        }
        self.view_dirty = true;
    }

    /// Stops before SLKTR closes. A music file that is being changed is finished first.
    pub(crate) fn stop_transfer(&mut self) {
        self.transfer.cancel.store(true, Ordering::Relaxed);
        self.transfer.wants.clear();
        if matches!(self.transfer.view, View::Exporting)
            && let Some(messages) = self.transfer.messages.take()
        {
            for message in messages {
                if let Message::Cues(outcome) = message {
                    self.keep_analysis_of(&outcome);
                }
            }
        }
    }

    /// Files that must stay as they are and in the library: on a deck, on their way there, or
    /// played.
    fn files_in_use(&self, played: bool) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self.deck_track_paths.iter().flatten().cloned().collect();
        paths.extend((0..2).flat_map(|deck| self.engine.incoming_deck_paths(deck)));
        if played {
            paths.extend(self.library.played_tracks.iter().map(PathBuf::from));
        }
        paths
    }

    /// Runs a step of this window on the library worker. The status line stays as it was, because
    /// the window says what happens.
    fn transfer_job(&mut self, start: impl FnOnce(&mut Self) -> Result<(), String>) {
        let status = self.status.clone();
        self.transfer.calling = true;
        let started = start(self);
        self.transfer.calling = false;
        self.status = status;
        if let Err(error) = started {
            self.transfer_job_refused(error);
        }
    }

    fn transfer_job_refused(&mut self, error: String) {
        match self.transfer.view {
            View::Reading | View::Importing => self.transfer.fail(Tab::Import, error),
            View::Exporting => self.transfer.fail(Tab::Export, error),
            _ => {
                self.transfer.searching = false;
                if let Some(import) = &mut self.transfer.import {
                    import.checking = false;
                }
                if self.transfer.tab == Tab::Export {
                    if self.transfer.export.to == ExportTo::Usb {
                        self.transfer.usb.plan = UsbPlanState::Waiting;
                        if error == "wait for the current library job to finish" {
                            self.transfer.usb.notice =
                                Some("Wait for the current library job to finish.".into());
                            self.transfer.usb.retry_plan = true;
                        } else if self.transfer.usb.resume {
                            self.usb_stop_resume(slktr_core::usb_export::UsbStop::Failed(error));
                        } else {
                            self.transfer.usb.plan = UsbPlanState::Failed(error);
                        }
                    } else {
                        self.transfer.export.plan = Plan::Failed(error);
                    }
                } else {
                    self.transfer.notice = Some(Notice::Text(error));
                }
            }
        }
    }

    /// Takes the next step of whatever is going on. True when the window looks different.
    pub(crate) fn poll_transfer(&mut self) -> bool {
        let mut changed = false;
        if matches!(self.transfer.view, View::Exporting) {
            *lock(&self.transfer.live) = self.files_in_use(false);
        }
        if let Some(search) = &self.transfer.search {
            match search.try_recv() {
                Ok(found) => {
                    self.libraries_found(found);
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.transfer.search = None;
                    self.transfer.searching = false;
                    changed = true;
                }
            }
        }
        while let Some(messages) = &self.transfer.messages {
            match messages.try_recv() {
                Ok(message) => {
                    self.transfer_message(message);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let tab = self.transfer.tab;
                    self.transfer.fail(tab, "SLKTR had a problem. Try again.");
                    changed = true;
                }
            }
        }
        if !self.library_worker_busy() && !self.transfer.wants.is_empty() {
            changed = true;
            match self.transfer.wants.remove(0) {
                Want::Search => self.start_search(),
                Want::Read => self.start_read(),
                Want::Compare => self.start_compare(),
                Want::Apply => self.start_apply(),
                Want::Plan => self.start_plan(),
                Want::Export => self.start_export_run(),
            }
        }
        if self.transfer.usb.retry_plan
            && !self.library_worker_busy()
            && self.transfer.usb_plan_rx.is_none()
        {
            self.usb_plan_again();
            changed = true;
        }
        if let Some(receive) = &self.transfer.usb_drives_rx {
            match receive.try_recv() {
                Ok(result) => {
                    self.transfer.usb_drives_rx = None;
                    self.usb_drives_result(result);
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.transfer.usb_drives_rx = None;
                    self.transfer.usb.drives =
                        DriveList::Failed("Could not ask the system for its drives.".into());
                    changed = true;
                }
            }
        }
        if let Some(receive) = &self.transfer.usb_plan_rx {
            match receive.try_recv() {
                Ok((revision, lists, result)) => {
                    self.transfer.usb_plan_rx = None;
                    self.usb_plan_arrived(revision, lists, result);
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.transfer.usb_plan_rx = None;
                    if matches!(self.transfer.usb.plan, UsbPlanState::Waiting) {
                        self.transfer.usb.plan =
                            UsbPlanState::Failed("SLKTR had a problem. Try again.".into());
                        changed = true;
                    }
                }
            }
        }
        if let Some(receive) = &self.transfer.usb_run_rx {
            match receive.try_recv() {
                Ok(report) => {
                    self.transfer.usb_run_rx = None;
                    self.usb_run_ended(report);
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.transfer.usb_run_rx = None;
                    if matches!(self.transfer.view, View::UsbCopying) {
                        let report = UsbReport {
                            stopped: Some(UsbStop::Failed(
                                "SLKTR had a problem. Try again.".into(),
                            )),
                            ..UsbReport::default()
                        };
                        self.usb_run_ended(report);
                        changed = true;
                    }
                }
            }
        }
        let live = self.transfer.usb_live.snapshot();
        if self.transfer.usb.progress != live {
            let copying = matches!(self.transfer.view, View::UsbCopying);
            self.transfer.usb.progress = live;
            changed |= copying;
        }
        let shown = self.transfer.progress.shown();
        if self.transfer.running() && shown != self.transfer.drawn {
            self.transfer.drawn = shown;
            changed = true;
        }
        self.view_dirty |= changed;
        changed
    }

    fn transfer_message(&mut self, message: Message) {
        match message {
            Message::Read(Ok((source, exchange))) => {
                self.transfer.messages = None;
                self.transfer.progress.set(2, 0);
                // Another USB drive at the letter of the one that RE-IMPORT means.
                let mut before = self.transfer.sources.iter();
                let other = before.any(|before| {
                    let volume = exchange.source.volume.as_ref();
                    before.format == source.format
                        && before.path == source.path
                        && !before.is(source.format, &source.path, volume)
                });
                if let Some(import) = &mut self.transfer.import {
                    import.one_click &= !other;
                    import.source = Some(source);
                    import.exchange = Some(Arc::new(*exchange));
                    self.transfer.want(Want::Compare);
                }
            }
            Message::Read(Err(ReadError::Unknown(reason))) => {
                self.leave_transfer_view();
                self.transfer.notice = Some(Notice::Text(reason));
            }
            Message::Read(Err(ReadError::Failed(reason))) => {
                self.transfer.fail(Tab::Import, reason);
            }
            Message::Written(Ok(report)) => {
                let export = &self.transfer.export;
                let cues = export.planned().and_then(|planned| planned.cues.clone());
                // Shown once the cues are written too.
                self.transfer.finished = Some(Box::new(Exported {
                    report,
                    format: export.format,
                    cues,
                    outcomes: Vec::new(),
                    stopped: false,
                }));
            }
            Message::Written(Err(reason)) => self.transfer.fail(Tab::Export, reason),
            Message::Cues(outcome) => {
                self.keep_analysis_of(&outcome);
                if let Some(finished) = &mut self.transfer.finished {
                    finished.outcomes.push(outcome);
                }
            }
            Message::End(complete) => {
                self.transfer.messages = None;
                match self.transfer.finished.take() {
                    Some(mut finished) => {
                        finished.stopped = !complete;
                        // What needs attention comes first.
                        finished
                            .outcomes
                            .sort_by_key(|file| !matches!(file.result, MarkResult::NotChanged(_)));
                        self.transfer.list_scroll = ScrollBarState::new();
                        self.transfer.view = View::Exported(finished);
                        self.tell_when_hidden("Export complete.", "Exportación completa.");
                    }
                    // Stopped before the first file.
                    None => self.show_transfer_page(Tab::Export),
                }
            }
        }
    }

    /// The bottom line says it, because nobody looks at the window.
    fn tell_when_hidden(&mut self, en: &'static str, es: &'static str) {
        if !self.transfer_open() {
            self.status = tr(en, es);
        }
    }
}

// ── Import ────────────────────────────────────────────────────────────────────────────────

impl State {
    /// SEARCH AGAIN, and opening the page. This is the only place that looks for libraries.
    pub(crate) fn search_libraries(&mut self) {
        if self.transfer.search.is_none() {
            self.transfer.searching = true;
            self.transfer.notice = None;
            self.transfer.want(Want::Search);
        }
    }

    fn start_search(&mut self) {
        self.transfer_job(|state| {
            state.start_library_read(
                TextKey::JobReadingImports,
                recorded_sources,
                |state, sources| match sources {
                    Ok(sources) => state.start_detection(sources),
                    Err(error) => state.transfer_job_refused(error),
                },
            )
        });
    }

    fn start_detection(&mut self, sources: Vec<RecordedSource>) {
        self.transfer.sources = sources
            .iter()
            .cloned()
            .map(|source| Before::of(source, None))
            .collect();
        let places = self.transfer.places.clone();
        let (send, receive) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("slktr-find-libraries".into())
            .spawn(move || {
                // A test or a snapshot must not look at the real computer.
                let nowhere = places.is_none() && (cfg!(test) || rune::is_headless());
                let _ = send.send(if nowhere {
                    Found {
                        sources: sources
                            .into_iter()
                            .map(|source| Before::of(source, Some(SourceStatus::NotChecked)))
                            .collect(),
                        detection: Detection::default(),
                    }
                } else {
                    let places = places.unwrap_or_else(Places::of_this_computer);
                    let mut sources = sources;
                    let status = check_sources(&places, &mut sources, TIME_LIMIT, &|| false);
                    Found {
                        sources: sources
                            .into_iter()
                            .zip(status)
                            .map(|(source, status)| Before::of(source, Some(status)))
                            .collect(),
                        detection: detect(&places, TIME_LIMIT, &|| false),
                    }
                });
            });
        match spawned {
            Ok(_) => self.transfer.search = Some(receive),
            Err(error) => self.transfer_job_refused(error.to_string()),
        }
    }

    fn libraries_found(&mut self, found: Found) {
        let transfer = &mut self.transfer;
        transfer.search = None;
        transfer.searching = false;
        transfer.sources = found.sources;
        transfer.detection = Some(found.detection);
    }

    /// REVIEW and RE-IMPORT.
    pub(crate) fn import_source(&mut self, format: ExchangeFormat, path: PathBuf, one_click: bool) {
        let source = Source {
            format,
            path,
            modified: None,
        };
        self.start_import(Pick::Source(source), one_click);
    }

    pub(crate) fn import_path(&mut self, path: PathBuf) {
        self.start_import(Pick::Path(path), false);
    }

    fn start_import(&mut self, pick: Pick, one_click: bool) {
        if self.library_job_busy() && !self.transfer.searching {
            self.transfer.notice = Some(Notice::Text(
                "Wait for the current library job to finish.".into(),
            ));
            return;
        }
        let source = match &pick {
            Pick::Source(source) => Some(source.clone()),
            Pick::Path(_) => None,
        };
        self.transfer.new_run();
        self.transfer.wants.clear();
        self.transfer.searching = self.transfer.search.is_some();
        self.transfer.notice = None;
        self.transfer.tab = Tab::Import;
        self.transfer.import = Some(Import {
            pick,
            source,
            exchange: None,
            mode: ImportMode::Merge,
            network: None,
            open_network: false,
            one_click,
            review: None,
            checking: false,
            agreed: false,
            notice: None,
        });
        self.transfer.view = View::Reading;
        self.transfer.want(Want::Read);
    }

    /// TRY AGAIN.
    pub(crate) fn retry_transfer(&mut self) {
        let failed = match &self.transfer.view {
            View::Failed(failure) => failure.tab,
            _ => return,
        };
        match self.transfer.import.take() {
            Some(import) if failed == Tab::Import => self.start_import(import.pick, false),
            _ => self.leave_transfer_view(),
        }
    }

    fn start_read(&mut self) {
        let run = self.transfer.run;
        self.transfer_job(|state| {
            state.start_library_read(
                TextKey::JobReadingLibrary,
                library_hosts,
                move |state, hosts| {
                    if state.transfer.run != run {
                        return;
                    }
                    match hosts {
                        Ok(hosts) => state.spawn_read(hosts),
                        Err(error) => state.transfer.fail(Tab::Import, error),
                    }
                },
            )
        });
    }

    fn spawn_read(&mut self, mut hosts: Vec<String>) {
        let Some(import) = &self.transfer.import else {
            return;
        };
        hosts.extend(trusted_hosts(import));
        let pick = import.pick.clone();
        let (progress, cancel) = (self.transfer.progress.clone(), self.transfer.cancel.clone());
        let (send, receive) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("slktr-import".into())
            .spawn(move || {
                let _ = send.send(Message::Read(read(pick, &hosts, &progress, &cancel)));
            });
        match spawned {
            Ok(_) => self.transfer.messages = Some(receive),
            Err(error) => self.transfer.fail(Tab::Import, error.to_string()),
        }
    }

    fn import_options(&self, import: &Import) -> ImportOptions {
        ImportOptions {
            mode: import.mode,
            trusted_hosts: trusted_hosts(import),
            in_use: self.files_in_use(true),
        }
    }

    /// Works out the numbers of the review. Writes nothing.
    fn start_compare(&mut self) {
        let Some(import) = &self.transfer.import else {
            return;
        };
        let Some(exchange) = import.exchange.clone() else {
            return;
        };
        let options = self.import_options(import);
        let (run, cancel) = (self.transfer.run, self.transfer.cancel.clone());
        self.transfer_job(|state| {
            state.start_library_read(
                TextKey::JobComparing,
                move |db| {
                    let cancelled = || cancel.load(Ordering::Relaxed);
                    preview_import(db, (*exchange).clone(), &options, &cancelled)
                        .map(|preview| Review::of(&preview))
                },
                move |state, review| {
                    if state.transfer.run != run {
                        return;
                    }
                    match review {
                        Ok(review) => state.show_import_review(review),
                        Err(error) => state.transfer.fail(Tab::Import, error),
                    }
                },
            )
        });
    }

    fn show_import_review(&mut self, review: Review) {
        let Some(import) = &mut self.transfer.import else {
            return;
        };
        // Choices made meanwhile have their own answer on the way.
        import.checking = self.transfer.wants.contains(&Want::Compare);
        if !review.hosts.is_empty() {
            import.network = Some((review.hosts.clone(), review.summary.not_opened));
        }
        let go_on = import.one_click && review.complete && review.hosts.is_empty();
        import.one_click = false;
        import.review = Some(review);
        if go_on {
            self.transfer.view = View::Importing;
            self.transfer.want(Want::Apply);
        } else {
            self.transfer.view = View::Review;
            self.tell_when_hidden(
                "The import is ready to review.",
                "La importación espera tu revisión.",
            );
        }
    }

    pub(crate) fn set_import_mode(&mut self, mode: ImportMode) {
        self.change_import(|import| import.mode = mode);
    }

    /// LEAVE OUT and OPEN THEM.
    pub(crate) fn set_open_network(&mut self, open: bool) {
        let Some(import) = &mut self.transfer.import else {
            return;
        };
        if import.open_network == open {
            return;
        }
        let format = import.source.as_ref().map(|source| source.format);
        if format.is_some_and(ExchangeFormat::cues_in_files) {
            // The cues are in those files, so they are read again.
            import.open_network = open;
            import.notice = None;
            self.transfer.new_run();
            self.transfer.view = View::Reading;
            self.transfer.want(Want::Read);
        } else {
            self.change_import(|import| import.open_network = open);
        }
    }

    fn change_import(&mut self, change: impl FnOnce(&mut Import)) {
        if let Some(import) = &mut self.transfer.import {
            change(import);
            import.checking = true;
            import.agreed = false;
            import.notice = None;
            self.transfer.want(Want::Compare);
        }
    }

    pub(crate) fn show_import_tracks(&mut self, kind: ListKind) {
        let Some(review) = self
            .transfer
            .import
            .as_ref()
            .and_then(|import| import.review.as_ref())
        else {
            return;
        };
        let rows = (0..review.changes.len())
            .filter(|&index| in_list(&review.changes[index], kind))
            .collect();
        self.transfer.list_scroll = ScrollBarState::new();
        self.transfer.view = View::Tracks(Listing { kind, rows });
    }

    pub(crate) fn show_import_notes(&mut self) {
        self.transfer.view = View::Notes;
    }

    /// IMPORT and IMPORT AND REMOVE.
    pub(crate) fn confirm_import(&mut self) {
        let Some(import) = &self.transfer.import else {
            return;
        };
        let Some(review) = &import.review else {
            return;
        };
        if import.checking || review.block.is_some() || !matches!(self.transfer.view, View::Review)
        {
            return;
        }
        if review.large && !import.agreed {
            self.ask(PendingModal::LargeRemoval);
            return;
        }
        if self.library_job_busy() {
            if let Some(import) = &mut self.transfer.import {
                import.notice = Some(Notice::Text(
                    "Wait for the current library job to finish.".into(),
                ));
            }
            return;
        }
        self.transfer.view = View::Importing;
        self.transfer.progress.set(0, 0);
        self.transfer.want(Want::Apply);
    }

    pub(crate) fn resolve_large_removal(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| *ask == PendingModal::LargeRemoval);
        if asked.is_some()
            && confirmed
            && let Some(import) = &mut self.transfer.import
        {
            import.agreed = true;
            self.confirm_import();
        }
    }

    /// Compares once more, and writes only what the user has seen.
    fn start_apply(&mut self) {
        let Some(import) = &self.transfer.import else {
            return;
        };
        let (Some(exchange), Some(seen)) = (import.exchange.clone(), import.review.clone()) else {
            return;
        };
        let options = self.import_options(import);
        let agreed = import.agreed;
        self.transfer_job(|state| {
            state.start_checked_library_mutation(
                TextKey::JobImporting,
                move |db| {
                    let mut preview = preview_import(db, (*exchange).clone(), &options, &|| false)?;
                    let now = Review::of(&preview);
                    if now != seen {
                        return Ok(Checked::NotNow(now));
                    }
                    if agreed {
                        preview.accept_large_removal();
                    }
                    Ok(Checked::Done(preview))
                },
                |db, preview| {
                    // The backup is ready by now.
                    let saved = local_now().unwrap_or_default();
                    let summary = apply_import(db, &preview)?;
                    let added: Vec<_> = preview
                        .changes()
                        .iter()
                        .filter(|change| change.action == TrackAction::Add && !change.missing)
                        .filter_map(|change| {
                            let found = FileFingerprint::from_path(&change.path)?;
                            Some((change.path.clone(), found))
                        })
                        .collect();
                    let done = Imported {
                        mode: preview.mode(),
                        summary,
                        warnings: preview.warnings().clone(),
                        saved,
                    };
                    Ok((done, added))
                },
                State::import_finished,
            )
        });
    }

    fn import_finished(&mut self, result: Result<Checked<(Imported, NewFiles), Review>, String>) {
        match result {
            Ok(Checked::Done((done, added))) => {
                // The source seldom has everything: BPM, key and beat grid come from the sound.
                for (path, fingerprint) in added {
                    self.queue_analysis(path, fingerprint, None);
                }
                self.library_visible = true;
                self.transfer.view = View::Imported(Box::new(done));
                self.tell_when_hidden("Import complete.", "Importación completa.");
            }
            Ok(Checked::NotNow(review)) => {
                self.show_import_review(review);
                if let Some(import) = &mut self.transfer.import {
                    import.agreed = false;
                    import.notice = Some(Notice::LibraryChanged);
                }
            }
            Err(error) => {
                self.log_library_fault(TextKey::SayImportFailed, &error);
                self.transfer.fail(Tab::Import, error);
                self.tell_when_hidden("The import stopped.", "La importación se detuvo.");
            }
        }
    }

    pub(crate) fn choose_import_file(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions::new()
            .filter(
                TextKey::DialogDjLibraries.text(self.settings.locale),
                &ExchangeFormat::import_extensions(),
            )
            .filter_label(TextKey::DialogDjLibraries.text(self.settings.locale));
        let options = FileDialogOptions {
            title: TextKey::DialogChooseDjFile
                .text(self.settings.locale)
                .into(),
            ..options
        };
        tx.open_file(options, State::import_dialog_closed);
    }

    pub(crate) fn choose_import_folder(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: TextKey::DialogChooseDjFolder
                .text(self.settings.locale)
                .into(),
            ..Default::default()
        };
        tx.open_folder(options, State::import_dialog_closed);
    }

    fn import_dialog_closed<E: std::fmt::Display>(
        &mut self,
        result: Result<Option<PathBuf>, E>,
        _: &mut Tx,
    ) {
        if !self.transfer_open() || !matches!(self.transfer.view, View::Page) {
            return;
        }
        match result {
            Ok(Some(path)) => self.import_path(path),
            Ok(None) => {}
            Err(error) => self.transfer.notice = Some(Notice::Text(error.to_string())),
        }
    }
}

fn trusted_hosts(import: &Import) -> Vec<String> {
    match &import.network {
        Some((hosts, _)) if import.open_network => hosts.clone(),
        _ => Vec::new(),
    }
}

fn in_list(change: &TrackChange, kind: ListKind) -> bool {
    match kind {
        ListKind::New => change.action == TrackAction::Add,
        ListKind::Updated => change.action == TrackAction::Update,
        ListKind::Unchanged => change.action == TrackAction::Unchanged,
        ListKind::Duplicates => change.action == TrackAction::Duplicate,
        ListKind::Missing => change.missing,
        ListKind::Unsupported => change.action == TrackAction::Unsupported,
        ListKind::OwnEdits => {
            !change.kept.is_empty() && !matches!(change.action, TrackAction::Keep(_))
        }
        ListKind::Gone => matches!(change.action, TrackAction::Remove | TrackAction::Keep(_)),
    }
}

fn read(
    pick: Pick,
    hosts: &[String],
    progress: &Progress,
    cancel: &AtomicBool,
) -> Result<(Source, Box<LibraryExchange>), ReadError> {
    let (format, path) = match pick {
        Pick::Source(source) => (source.format, source.path),
        Pick::Path(path) => recognize(&path).map_err(ReadError::Unknown)?,
    };
    let cancelled = || {
        progress.done.fetch_add(1, Ordering::Relaxed);
        cancel.load(Ordering::Relaxed)
    };
    let files = |count| progress.set(1, count);
    let exchange =
        read_for_import(format, &path, hosts, &files, &cancelled).map_err(ReadError::Failed)?;
    let source = Source {
        format,
        path: exchange.source.path.clone(),
        modified: exchange.source.modified_unix_ms,
    };
    Ok((source, Box::new(exchange)))
}

// ── Export ────────────────────────────────────────────────────────────────────────────────

impl State {
    /// A choice changed, so what the export writes has to be worked out again.
    pub(crate) fn change_export(&mut self, change: impl FnOnce(&mut Setup)) {
        change(&mut self.transfer.export);
        self.transfer.export.notice = None;
        self.transfer.usb.replace_lists = false;
        self.transfer.usb.replace_tracks = false;
        self.transfer.usb.expected_id = None;
        self.plan_export_again();
    }

    fn plan_export_again(&mut self) {
        let transfer = &mut self.transfer;
        let export = &mut transfer.export;
        export.revision = export.revision.wrapping_add(1);
        export.plan = Plan::Waiting;
        for (slot, format) in export.paths.iter_mut().zip(ExportTarget::FORMATS) {
            if slot.is_none() {
                *slot = first_path(format, transfer.places.as_ref());
            }
        }
        let crates = &self.library.custom_crates;
        let imported = &self.library.virtual_crates;
        export.chosen.retain(|id| match id {
            CrateId::Crate(name) => crates.iter().any(|found| found.name == *name),
            CrateId::Imported(id) => imported.iter().any(|found| found.id == *id),
        });
        if export.to == ExportTo::Usb {
            self.usb_plan_again();
            return;
        }
        if export.path().is_some() && !export.nothing_chosen() {
            transfer.want(Want::Plan);
        }
    }

    fn start_plan(&mut self) {
        let export = &self.transfer.export;
        let Some(target) = export.target().filter(|_| !export.nothing_chosen()) else {
            return;
        };
        let (selection, revision) = (export.selection(), export.revision);
        let in_use = export.has_cues().then(|| self.files_in_use(false));
        self.transfer_job(|state| {
            state.start_library_read(
                TextKey::JobPlanningExport,
                move |db| plan(db, &target, &selection, in_use).map(|(_, planned, _)| planned),
                move |state, planned| {
                    let export = &mut state.transfer.export;
                    if export.revision == revision {
                        export.plan = match planned {
                            Ok(planned) => Plan::Ready(Box::new(planned)),
                            Err(error) => Plan::Failed(error),
                        };
                    }
                },
            )
        });
    }

    /// EXPORT and REPLACE.
    pub(crate) fn confirm_export(&mut self) {
        let Some(planned) = self.transfer.export.planned() else {
            return;
        };
        let files = planned.cues.as_ref().map_or(0, |cues| cues.files);
        if self.library_job_busy() {
            self.transfer.export.notice = Some(Notice::Text(
                "Wait for the current library job to finish.".into(),
            ));
        } else if files > 0 {
            self.ask(PendingModal::ChangeMusicFiles);
        } else {
            self.begin_export();
        }
    }

    pub(crate) fn resolve_change_music_files(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| *ask == PendingModal::ChangeMusicFiles);
        if asked.is_some() && confirmed {
            self.begin_export();
        }
    }

    fn begin_export(&mut self) {
        self.transfer.new_run();
        self.transfer.finished = None;
        self.transfer.export.notice = None;
        self.transfer.view = View::Exporting;
        self.transfer.want(Want::Export);
    }

    /// Plans once more, and writes only what the user has seen.
    fn start_export_run(&mut self) {
        let export = &self.transfer.export;
        let (Some(target), Some(seen)) = (export.target(), export.planned().cloned()) else {
            self.show_transfer_page(Tab::Export);
            return;
        };
        let selection = export.selection();
        let in_use = export.has_cues().then(|| self.files_in_use(false));
        let backups = self
            .library_file()
            .ok()
            .and_then(|file| Some(file.parent()?.join("backups")));
        let Some(backups) = backups else {
            self.transfer
                .fail(Tab::Export, "The library is not available.");
            return;
        };
        self.transfer_job(|state| {
            let wanted = target.clone();
            state.start_library_read(
                TextKey::JobPreparingExport,
                move |db| plan(db, &wanted, &selection, in_use),
                move |state, plan| match plan {
                    Err(error) => state.transfer.fail(Tab::Export, error),
                    // Stopped while it was worked out.
                    Ok(_) if state.transfer.cancelling() => {
                        state.show_transfer_page(Tab::Export);
                    }
                    Ok((_, now, _)) if now != seen => {
                        state.show_transfer_page(Tab::Export);
                        state.transfer.export.notice = Some(Notice::ExportChanged);
                    }
                    Ok((exchange, now, marks)) => {
                        state.spawn_export(exchange, target, now.replaces, marks, backups);
                    }
                },
            )
        });
    }

    fn spawn_export(
        &mut self,
        exchange: LibraryExchange,
        target: ExportTarget,
        agreed: Vec<String>,
        marks: Option<MarkPlan>,
        backups: PathBuf,
    ) {
        let (progress, cancel) = (self.transfer.progress.clone(), self.transfer.cancel.clone());
        let live = self.transfer.live.clone();
        *lock(&live) = self.files_in_use(false);
        let (send, receive) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("slktr-export".into())
            .spawn(move || {
                let report = run_export(&exchange, &target, &agreed, &backups);
                let written = report.is_ok();
                let _ = send.send(Message::Written(report));
                let jobs = marks.map(|marks| marks.ready).unwrap_or_default();
                if !written {
                    return;
                }
                progress.set(1, jobs.len());
                if let Some(job) = jobs.first() {
                    job.title.clone_into(&mut lock(&progress.name));
                }
                let mut titles = jobs.iter().skip(1).map(|job| &job.title);
                let complete = write_file_marks(
                    &jobs,
                    &|| lock(&live).clone(),
                    &|| cancel.load(Ordering::Relaxed),
                    &mut |outcome| {
                        progress.done.fetch_add(1, Ordering::Relaxed);
                        if let Some(title) = titles.next() {
                            title.clone_into(&mut lock(&progress.name));
                        }
                        let _ = send.send(Message::Cues(outcome));
                    },
                );
                let _ = send.send(Message::End(complete));
            });
        match spawned {
            Ok(_) => self.transfer.messages = Some(receive),
            Err(error) => self.transfer.fail(Tab::Export, error.to_string()),
        }
    }

    /// The sound of a file with new cues is the same, so its analysis stays valid.
    fn keep_analysis_of(&mut self, outcome: &MarkOutcome) {
        if let MarkResult::Written { before, after } = &outcome.result
            && self
                .analysis_cache
                .replace_fingerprint(&outcome.path, *before, *after)
        {
            self.schedule_library_save();
        }
    }

    pub(crate) fn choose_export_place(&mut self, tx: &mut Tx) {
        let export = &self.transfer.export;
        let format = export.format;
        let title = match format {
            ExchangeFormat::Rekordbox => TextKey::UiSaveRekordbox,
            ExchangeFormat::Traktor => TextKey::UiSaveTraktor,
            ExchangeFormat::Serato => TextKey::UiChooseSerato,
            _ => TextKey::UiChoosePlaylistFolder,
        };
        let start = export.path().and_then(|path| path.parent());
        let options = FileDialogOptions {
            title: title.text(self.settings.locale).into(),
            directory: start.filter(|folder| folder.is_dir()).map(Path::to_owned),
            ..Default::default()
        };
        let Some(extension) = format.export_extension() else {
            tx.open_folder(options, move |state: &mut State, result, _| {
                state.export_place_chosen(format, result);
            });
            return;
        };
        let options = FileDialogOptions {
            file_name: Some(format!("SLKTR.{extension}")),
            ..options.filter(extension, &[extension])
        };
        tx.save_file(options, move |state: &mut State, result, _| {
            state.export_place_chosen(format, result);
        });
    }

    fn export_place_chosen<E: std::fmt::Display>(
        &mut self,
        format: ExchangeFormat,
        result: Result<Option<PathBuf>, E>,
    ) {
        match result {
            Ok(Some(path)) => self.change_export(|export| export.set_path(format, path)),
            Ok(None) => {}
            Err(error) => {
                self.transfer.export.notice = Some(Notice::Text(error.to_string()));
            }
        }
    }

    pub(crate) fn open_transfer_folder(&mut self, copies: bool) {
        let View::Exported(done) = &self.transfer.view else {
            return;
        };
        let folder = match &done.report.copies {
            Some(folder) if copies => folder.clone(),
            _ => done.folder().to_owned(),
        };
        if let Err(error) = recording::export::show_folder(&folder) {
            self.status = say!(TextKey::SayCouldNotOpenTheFolder, reason(&error));
        }
    }
}

impl Setup {
    pub(crate) fn set_path(&mut self, format: ExchangeFormat, mut path: PathBuf) {
        // Serato looks for its folder by name, in the Music folder or at the start of a drive.
        let named = path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("_Serato_"));
        if format == ExchangeFormat::Serato && !named {
            path.push("_Serato_");
        }
        if let Some(slot) = ExportTarget::FORMATS
            .iter()
            .position(|other| *other == format)
        {
            self.paths[slot] = Some(path);
        }
    }
}

type Worked = (LibraryExchange, Planned, Option<MarkPlan>);

/// Writes nothing. `in_use` is only there when the music files get cues.
fn plan(
    db: &LibraryDb,
    target: &ExportTarget,
    selection: &ExportSelection,
    in_use: Option<Vec<PathBuf>>,
) -> Result<Worked, String> {
    let exchange = export_library(db, "SLKTR", selection, &|| false)?;
    let mut plan = plan_export(&exchange, target)?;
    let marks = in_use.map(|in_use| plan_marks(&exchange, &plan.crate_tracks, &in_use));
    if let Some(marks) = &marks {
        plan = plan.with_marks(marks);
    }
    let planned = Planned {
        report: plan.report,
        replaces: plan.replaces,
        cues: marks.as_ref().map(CueCounts::of),
    };
    Ok((exchange, planned, marks))
}

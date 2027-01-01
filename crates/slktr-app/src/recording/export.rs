//! The export window: what it holds, and what its buttons do. `ui::export_modal` draws it.

use super::{clock, file_size, local_time, sentence};
use crate::overlays::Editor;
use crate::{RecordingUi, State};
use rune::{TextEdit, Tx};
use slktr_core::i18n::reason;
use slktr_core::i18n::{Text, TextKey, say};
use slktr_core::recording::TakeFormat;
use slktr_core::recording::export::{
    EncoderFallback, EncoderState, ExportChoices, ExportControl, ExportError, ExportReport,
    ExportRequest, FileStage, MainFormat, Mp3Encoder, Mp3Preset, Mp3Program, Stem, TakeSource,
    estimated_bytes, mp3_problem, planned_files, unused_name,
};
use slktr_core::recording::tracklist::TakeLog;
use slktr_core::tooltips::Locale;
use slktr_ui::scrollbar::ScrollBarState;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

const STEMS: [Stem; 3] = [Stem::Master, Stem::MusicOnly, Stem::Mic];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ExportPage {
    #[default]
    Files,
    Tracklist,
}

#[derive(Debug, Default)]
pub(crate) enum ExportView {
    #[default]
    Setup,
    Running,
    /// A sentence for the user.
    Failed(String),
    Done(Box<ExportReport>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowKind {
    /// Its place in the log of the take.
    Track(usize),
    Marker(usize),
}

/// A line on the TRACKLIST page.
pub(crate) struct ListRow {
    pub kind: RowKind,
    pub frame: u64,
    pub deck: u8,
    pub text: TextEdit,
    /// What `text` was. An unchanged name keeps its artist and title as they are.
    original: String,
    /// Left out of the tracklist, and can come back.
    pub left_out: bool,
}

/// A file that an export of this take made and checked.
#[derive(Clone, Debug)]
pub(crate) struct SavedFile {
    pub path: PathBuf,
    pub bytes: u64,
    /// What it holds, if it is a WAV or FLAC file.
    full_quality: Option<Stem>,
}

/// The export of the take that waits. It outlives the window, so HIDE and Escape lose nothing.
pub(crate) struct TakeExport {
    pub id: u64,
    pub source: TakeSource,
    pub started_unix: u64,
    pub page: ExportPage,
    pub view: ExportView,
    pub name: TextEdit,
    pub folder: PathBuf,
    pub choices: ExportChoices,
    pub rows: Vec<ListRow>,
    /// Files that the next export would replace. The button says so.
    pub replace: Vec<PathBuf>,
    /// Why the last button did nothing.
    pub notice: Option<Text>,
    pub control: Option<Arc<ExportControl>>,
    /// The audio files of the running export.
    pub running: Vec<PathBuf>,
    /// The checked audio files of every export of this take in this run.
    pub saved: Vec<SavedFile>,
    /// The sizes of the files of the last export, in the order of the report.
    pub sizes: Vec<u64>,
    quick: bool,
    pub scroll: ScrollBarState,
    /// What the screen showed last: thousandths, the file and its stage.
    shown: (u32, Option<(usize, FileStage)>),
}

pub(crate) fn stem_name(stem: Stem) -> TextKey {
    match stem {
        Stem::Master => TextKey::CommonStemMaster,
        Stem::MusicOnly => TextKey::ExportStemMusicOnly,
        Stem::Mic => TextKey::CommonStemMic,
    }
}

pub(crate) const fn main_name(locale: Locale, main: MainFormat) -> &'static str {
    match main {
        MainFormat::Wav16 => TextKey::ExportWav16.text(locale),
        MainFormat::Wav24 => TextKey::ExportWav24.text(locale),
        MainFormat::Wav32Float => TextKey::ExportWav32.text(locale),
        MainFormat::Flac => "FLAC",
        MainFormat::Off => "Off",
    }
}

fn list_names(locale: Locale, names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => say::RecordingExportListAnd {
            list: first.join(", "),
            last,
        }
        .with(locale),
    }
}

/// What DELETE ORIGINAL would lose, in plain words. `None` when every recorded track is saved in
/// full quality.
pub(crate) fn loss_warning(
    locale: Locale,
    multitrack: bool,
    saved: &[SavedFile],
) -> Option<String> {
    let recorded = if multitrack { &STEMS[..] } else { &STEMS[..1] };
    let missing: Vec<&str> = recorded
        .iter()
        .filter(|stem| !saved.iter().any(|file| file.full_quality == Some(**stem)))
        .map(|stem| match stem {
            Stem::MusicOnly => TextKey::RecordingExportMusicStem.text(locale),
            Stem::Master | Stem::Mic => stem_name(*stem).text(locale),
        })
        .collect();
    if missing.is_empty() {
        return None;
    }
    if missing.len() < recorded.len() {
        let (count, stems) = (missing.len(), list_names(locale, &missing));
        return Some(say::RecordingExportLostStems { count, stems }.with(locale));
    }
    let key = if saved.len() == 1 {
        TextKey::RecordingExportMp3OnlyOne
    } else {
        TextKey::RecordingExportMp3OnlyMultiple
    };
    Some(key.text(locale).to_owned())
}

/// What Quick Save makes: always full quality and every recorded track.
pub(crate) fn quick_choices(last: &ExportChoices, sample_rate: u32) -> ExportChoices {
    let mut choices = last.clone();
    if choices.main == MainFormat::Off {
        choices.main = MainFormat::Wav24;
    }
    choices.stems = STEMS.to_vec();
    if mp3_problem(sample_rate).is_some() {
        choices.mp3 = None;
    }
    choices
}

/// "WAV 24-bit, MP3 320 · Master, music, mic · CUE, TXT". Quick Save always makes all three.
pub(crate) fn describe(locale: Locale, choices: &ExportChoices, multitrack: bool) -> String {
    let mut audio = Vec::new();
    if choices.main != MainFormat::Off {
        audio.push(main_name(locale, choices.main));
    }
    match choices.mp3 {
        Some(Mp3Preset::Kbps320) => audio.push("MP3 320"),
        Some(Mp3Preset::V0) => audio.push("MP3 V0"),
        None => {}
    }
    let mut parts = vec![audio.join(", ")];
    let saved = if multitrack {
        TextKey::RecordingStemSummary.text(locale)
    } else {
        TextKey::RecordingFullMix.text(locale)
    };
    parts.push(saved.to_owned());
    let lists = choices.tracklist;
    let lists: Vec<&str> = [(lists.cue, "CUE"), (lists.txt, "TXT"), (lists.json, "JSON")]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
    if !lists.is_empty() {
        parts.push(lists.join(", "));
    }
    parts.join(" · ")
}

/// The user's music folder, or the home folder.
fn default_folder() -> PathBuf {
    let home = ["USERPROFILE", "HOME"]
        .into_iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from)
        .unwrap_or_default();
    let music = home.join("Music");
    if music.is_dir() { music } else { home }
}

fn list_rows(log: &TakeLog) -> Vec<ListRow> {
    let tracks = log.tracks.iter().enumerate().map(|(index, track)| {
        let name = if track.artist.is_empty() {
            track.title.clone()
        } else {
            format!("{} - {}", track.artist, track.title)
        };
        (RowKind::Track(index), track.start, track.deck, name)
    });
    let markers = log.markers.iter().enumerate().map(|(index, marker)| {
        let name = if marker.title.is_empty() {
            format!("Marker {}", index + 1)
        } else {
            marker.title.clone()
        };
        (RowKind::Marker(index), marker.frame, 0, name)
    });
    let mut rows: Vec<ListRow> = tracks
        .chain(markers)
        .map(|(kind, frame, deck, name)| ListRow {
            kind,
            frame,
            deck,
            text: TextEdit::new(name.clone()),
            original: name,
            left_out: false,
        })
        .collect();
    rows.sort_by_key(|row| row.frame);
    rows
}

impl TakeExport {
    fn new(
        id: u64,
        source: TakeSource,
        started_unix: u64,
        choices: ExportChoices,
        folder: PathBuf,
    ) -> Self {
        let name = local_time::file_stamp(started_unix)
            .map_or_else(|| "SLKTR recording".to_owned(), |at| format!("SLKTR {at}"));
        Self {
            id,
            rows: list_rows(&source.log),
            source,
            started_unix,
            page: ExportPage::default(),
            view: ExportView::default(),
            name: TextEdit::new(name),
            folder,
            choices,
            replace: Vec::new(),
            notice: None,
            control: None,
            running: Vec::new(),
            saved: Vec::new(),
            sizes: Vec::new(),
            quick: false,
            scroll: ScrollBarState::new(),
            shown: (0, None),
        }
    }

    pub fn format(&self) -> TakeFormat {
        self.source.format
    }

    pub fn multitrack(&self) -> bool {
        self.source.format.channels > 2
    }

    pub fn seconds(&self) -> f64 {
        self.source.frames as f64 / f64::from(self.source.format.sample_rate.max(1))
    }

    pub fn bytes(&self) -> u64 {
        self.source.frames * u64::from(self.source.format.channels) * 4
    }

    /// Why MP3 is off for this take.
    pub fn mp3_problem(&self) -> Option<String> {
        mp3_problem(self.source.format.sample_rate)
    }

    /// The choices that this take allows. The user's MP3 choice stays for the next take.
    pub fn usable_choices(&self) -> ExportChoices {
        let mut choices = self.choices.clone();
        if self.mp3_problem().is_some() {
            choices.mp3 = None;
        }
        choices
    }

    fn request(&self) -> ExportRequest {
        ExportRequest {
            folder: self.folder.clone(),
            name: self.name.text.clone(),
            choices: self.usable_choices(),
            encoder: Mp3Encoder::default(),
            replace: !self.replace.is_empty(),
        }
    }

    /// The files that EXPORT would make, audio first, and how many of them are audio.
    pub fn planned(&self) -> (Vec<PathBuf>, usize) {
        let files = planned_files(&self.request(), self.source.format.channels);
        let lists = self.choices.tracklist;
        let lists = [lists.cue, lists.txt, lists.json]
            .into_iter()
            .filter(|on| *on)
            .count();
        let audio = files.len().saturating_sub(lists);
        (files, audio)
    }

    pub fn estimated_bytes(&self) -> u64 {
        estimated_bytes(&self.source, &self.usable_choices())
    }

    /// The tracklist as the user left it. Times stay as they were recorded.
    pub fn log(&self) -> TakeLog {
        let mut log = TakeLog::default();
        for row in self.rows.iter().filter(|row| !row.left_out) {
            let text = row.text.text.trim();
            let changed = text != row.original;
            match row.kind {
                RowKind::Track(index) => {
                    let Some(mut track) = self.source.log.tracks.get(index).cloned() else {
                        continue;
                    };
                    if changed {
                        let (artist, title) = text.split_once(" - ").unwrap_or(("", text));
                        track.artist = artist.trim().to_owned();
                        track.title = title.trim().to_owned();
                    }
                    log.tracks.push(track);
                }
                RowKind::Marker(index) => {
                    let Some(mut marker) = self.source.log.markers.get(index).cloned() else {
                        continue;
                    };
                    // "Marker 2" is only shown, so that a marker left out renumbers the rest.
                    if changed {
                        marker.title = text.to_owned();
                    }
                    log.markers.push(marker);
                }
            }
        }
        log
    }

    /// Tracks and markers that go into the files.
    pub fn counts(&self) -> (usize, usize) {
        let kept = self.rows.iter().filter(|row| !row.left_out);
        let (tracks, markers): (Vec<_>, Vec<_>) =
            kept.partition(|row| matches!(row.kind, RowKind::Track(_)));
        (tracks.len(), markers.len())
    }

    /// A choice changed, so what was said about the old one no longer counts.
    pub fn touched(&mut self) {
        self.replace.clear();
        self.notice = None;
    }

    pub fn percent(&self) -> u32 {
        self.control
            .as_ref()
            .map_or(0, |control| (control.progress() * 100.0) as u32)
    }

    pub fn warning(&self, locale: Locale) -> Option<String> {
        loss_warning(locale, self.multitrack(), &self.saved)
    }

    /// Adds the checked files of one export. A file made again counts once.
    fn remember(&mut self, report: &ExportReport) {
        let size = |path: &Path| std::fs::metadata(path).map_or(0, |data| data.len());
        self.sizes = report.files.iter().map(|path| size(path)).collect();
        for path in self.running.drain(..) {
            self.saved.retain(|file| file.path != path);
            self.saved.push(SavedFile {
                bytes: size(&path),
                full_quality: report
                    .full_quality
                    .iter()
                    .find(|(_, file)| *file == path)
                    .map(|(stem, _)| *stem),
                path,
            });
        }
    }

    /// Forgets the saved files that are gone or changed, and returns their names.
    fn drop_missing(&mut self) -> Vec<String> {
        let mut gone = Vec::new();
        self.saved.retain(|file| {
            let there = std::fs::metadata(&file.path)
                .is_ok_and(|data| data.is_file() && data.len() == file.bytes);
            if !there {
                let name = file.path.file_name().unwrap_or_default();
                gone.push(name.to_string_lossy().into_owned());
            }
            there
        });
        gone
    }
}

fn fallback_note(fallback: EncoderFallback) -> Text {
    let program = fallback.program.name();
    if fallback.missing {
        say::RecordingEncoderAfterMissing { program }.say()
    } else {
        say::RecordingEncoderAfterFailed { program }.say()
    }
}

/// The lines under the files: what changed on the way, so that nothing passes in silence.
pub(crate) fn report_notes(locale: Locale, report: &ExportReport, sample_rate: u32) -> Vec<String> {
    let mut notes = Vec::new();
    if report.silent {
        notes.push(TextKey::RecordingExportSilentNote.text(locale).into());
    }
    let lowered = |db: Option<f32>| db.map(|db| format!("{:.1} dB", (-db).max(0.1)));
    if let Some(db) = lowered(report.master_gain_db) {
        notes.push(say::RecordingExportMasterLevelNote { db: &db }.with(locale));
    }
    if let Some(db) = lowered(report.stem_gain_db) {
        notes.push(say::RecordingExportStemLevelNote { db: &db }.with(locale));
    }
    if let Some(db) = lowered(report.mp3_gain_db) {
        notes.push(say::RecordingExportMp3LevelNote { db: &db }.with(locale));
    }
    if let Some(fallback) = report.mp3_fallback {
        notes.push(fallback_note(fallback).get(locale).to_owned());
    }
    let cut = |frames: u64| clock((frames / u64::from(sample_rate.max(1))) as usize);
    if report.trimmed_start + report.trimmed_end > 0 {
        notes.push(
            say::RecordingExportTrimmedNote {
                start: cut(report.trimmed_start),
                end: cut(report.trimmed_end),
            }
            .with(locale),
        );
    }
    notes
}

/// Opens a folder in the file manager.
pub(crate) fn show_folder(folder: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(folder).spawn().map(drop)
}

/// What SLKTR knows about the chosen MP3 program. Asking it takes a moment, so a thread does it.
#[derive(Default)]
pub(crate) struct EncoderCheck {
    asked: Option<Mp3Encoder>,
    answer: Option<Receiver<Option<EncoderState>>>,
    /// `None` until the answer is there.
    pub state: Option<EncoderState>,
}

impl EncoderCheck {
    /// For snapshots and tests, which do not look at the real computer.
    #[cfg(any(debug_assertions, test))]
    pub fn stage(encoder: &Mp3Encoder, state: EncoderState) -> Self {
        Self {
            asked: Some(encoder.clone()),
            answer: None,
            state: Some(state),
        }
    }
}

impl State {
    /// Looks for the chosen MP3 program while `shown`, and again each time a window shows it.
    pub(crate) fn poll_mp3_encoder(&mut self, shown: bool) -> bool {
        let wanted = &self.settings.mp3_encoder;
        let check = &mut self.encoder_check;
        if !shown {
            if !(cfg!(test) || rune::is_headless()) {
                *check = EncoderCheck::default();
            }
            return false;
        }
        if check.asked.as_ref() != Some(wanted) {
            *check = EncoderCheck {
                asked: Some(wanted.clone()),
                ..EncoderCheck::default()
            };
            if wanted.program != Mp3Program::BuiltIn && !cfg!(test) && !rune::is_headless() {
                let (send, answer) = mpsc::channel();
                let encoder = wanted.clone();
                let started = std::thread::Builder::new()
                    .name("mp3-encoder-check".into())
                    .spawn(move || send.send(encoder.find()));
                check.answer = started.is_ok().then_some(answer);
            }
            return true;
        }
        let Some(answer) = check.answer.as_ref().and_then(|it| it.try_recv().ok()) else {
            return false;
        };
        check.answer = None;
        check.state = answer;
        true
    }

    /// Why the built-in encoder will make the MP3, although another program is chosen.
    pub(crate) fn encoder_problem(&self, locale: Locale) -> Option<String> {
        let program = self.settings.mp3_encoder.program.name();
        match self.encoder_check.state.as_ref()? {
            EncoderState::Ready(_) => None,
            EncoderState::Missing => {
                Some(say::RecordingEncoderBeforeMissing { program }.with(locale))
            }
            EncoderState::Wrong(_) | EncoderState::NoMp3(_) => {
                Some(say::RecordingEncoderBeforeWrong { program }.with(locale))
            }
        }
    }

    pub(crate) fn choose_mp3_program(&mut self, tx: &mut Tx) {
        let encoder = &self.settings.mp3_encoder;
        let asked = encoder.program;
        let options = rune::FileDialogOptions {
            title: say::RecordingEncoderChooseTitle {
                program: asked.name(),
            }
            .with(self.settings.locale),
            directory: encoder
                .chosen()
                .and_then(Path::parent)
                .map(Path::to_path_buf),
            ..Default::default()
        };
        tx.open_file(options, move |state: &mut State, result, _| match result {
            // The choice of program may have changed behind the dialog.
            Ok(Some(file)) if state.settings.mp3_encoder.program == asked => {
                state.settings.mp3_encoder.choose(file);
                state.encoder_check = EncoderCheck::default();
                state.save_settings();
            }
            Ok(_) => {}
            Err(error) => {
                state.status = say::RecordingEncoderChooseError {
                    error: error.to_string(),
                }
                .say();
            }
        });
    }

    pub(crate) fn take_export_mut(&mut self) -> Option<&mut TakeExport> {
        self.take_export.as_deref_mut()
    }

    /// The export of the waiting take, made at the first look.
    fn prepare_export(&mut self, id: u64) -> bool {
        if self.take_export.as_ref().is_some_and(|take| take.id == id) {
            return true;
        }
        let Some(waiting) = self.engine.waiting_recording(id) else {
            return false;
        };
        let folder = self
            .settings
            .recording_folder
            .clone()
            .unwrap_or_else(default_folder);
        self.take_export = Some(Box::new(TakeExport::new(
            id,
            waiting.source,
            waiting.started_unix,
            self.settings.record_export.clone(),
            folder,
        )));
        true
    }

    /// SAVE, and REC while a take waits.
    pub(super) fn save_take(&mut self, id: u64) {
        let finished = self
            .take_export
            .as_ref()
            .is_some_and(|take| take.id == id && !matches!(take.view, ExportView::Setup));
        // After a failure or a finished export there is something to read first.
        if self.settings.record_quick_save && !finished && !self.export_window_open() {
            self.quick_save(id);
        } else {
            self.open_export(id);
        }
    }

    /// Opens the window on whatever the export is doing.
    pub(crate) fn open_export(&mut self, id: u64) {
        if self
            .editor()
            .is_some_and(|editor| !matches!(editor, Editor::Export))
        {
            self.status = TextKey::RecordingExportCloseFirst.into();
        } else if self.prepare_export(id) {
            self.open_editor(Editor::Export);
        }
    }

    pub(crate) fn export_window_open(&self) -> bool {
        matches!(self.editor(), Some(Editor::Export))
    }

    /// The window closed. A running export goes on, and a finished one was seen.
    pub(crate) fn export_window_closed(&mut self) {
        if let Some(take) = self.take_export_mut()
            && !matches!(take.view, ExportView::Running)
        {
            take.view = ExportView::Setup;
            take.touched();
        }
    }

    pub(crate) fn export_more(&mut self) {
        if let Some(take) = self.take_export_mut() {
            take.view = ExportView::Setup;
            take.touched();
        }
    }

    /// EXPORT and REPLACE.
    pub(crate) fn start_export(&mut self) {
        let RecordingUi::Pending(id) = self.recording else {
            return;
        };
        let Some(take) = self.take_export.as_deref_mut().filter(|take| take.id == id) else {
            return;
        };
        take.notice = None;
        let (files, _) = take.planned();
        if take.replace.is_empty() {
            take.replace = files.into_iter().filter(|path| path.exists()).collect();
            if !take.replace.is_empty() {
                return;
            }
        }
        self.settings.record_export = take.choices.clone();
        let request = take.request();
        self.save_settings();
        self.run_export(id, request, false);
    }

    fn quick_save(&mut self, id: u64) {
        if !self.prepare_export(id) {
            return;
        }
        let Some(take) = self.take_export_mut() else {
            return;
        };
        let format = take.format();
        let mut request = take.request();
        request.choices = quick_choices(&take.choices, format.sample_rate);
        request.replace = false;
        request.name = unused_name(&request, format.channels);
        self.run_export(id, request, true);
    }

    fn run_export(&mut self, id: u64, mut request: ExportRequest, quick: bool) {
        request.encoder = self.settings.mp3_encoder.clone();
        let Some(take) = self.take_export.as_deref_mut() else {
            return;
        };
        let audio: Vec<PathBuf> = {
            let mut only_audio = request.choices.clone();
            only_audio.tracklist = slktr_core::recording::export::TracklistFiles {
                cue: false,
                txt: false,
                json: false,
            };
            let request = ExportRequest {
                folder: request.folder.clone(),
                name: request.name.clone(),
                choices: only_audio,
                encoder: Mp3Encoder::default(),
                replace: false,
            };
            planned_files(&request, take.source.format.channels)
        };
        match self.engine.export_recording(id, request, take.log()) {
            Ok(control) => {
                take.running = audio;
                take.control = Some(control);
                take.view = ExportView::Running;
                take.quick = quick;
                take.replace.clear();
                self.recording = RecordingUi::Exporting(id);
                self.status = if quick {
                    TextKey::RecordingExportQuickRunningStatus.into()
                } else {
                    TextKey::RecordingExportRunningStatus.into()
                };
            }
            Err(error) => {
                self.status = say::RecordingExportErrorStatus {
                    error: sentence(&error),
                }
                .say();
                take.notice = Some(self.status.clone());
            }
        }
    }

    pub(crate) fn cancel_export(&mut self) {
        if let Some(control) = self
            .take_export
            .as_ref()
            .and_then(|take| take.control.as_ref())
        {
            control.cancel();
        }
    }

    /// Whether the progress on the screen is out of date.
    pub(super) fn poll_export(&mut self) -> bool {
        let Some(take) = self.take_export_mut() else {
            return false;
        };
        let Some(control) = &take.control else {
            return false;
        };
        let working = (0..take.running.len())
            .map(|index| (index, control.file_stage(index)))
            .find(|(_, stage)| matches!(stage, FileStage::Writing | FileStage::Checking));
        let now = (take.percent(), working);
        std::mem::replace(&mut take.shown, now) != now
    }

    pub(super) fn export_finished(&mut self, result: Result<ExportReport, ExportError>) {
        let RecordingUi::Exporting(id) = self.recording else {
            return;
        };
        self.recording = RecordingUi::Pending(id);
        let hidden = !self.export_window_open();
        let Some(take) = self.take_export.as_deref_mut() else {
            return;
        };
        take.control = None;
        let quick = std::mem::take(&mut take.quick);
        match result {
            Ok(report) => {
                take.remember(&report);
                let count = report.files.len();
                let folder = take.folder.display().to_string();
                let mut notes = if report.silent {
                    TextKey::RecordingExportSilentStatus.into()
                } else {
                    Text::default()
                };
                if let Some(fallback) = report.mp3_fallback {
                    notes.push(" ");
                    notes.push(fallback_note(fallback));
                }
                take.view = ExportView::Done(Box::new(report));
                self.status = say::RecordingExportFinishedStatus {
                    count,
                    folder: &folder,
                    notes: &notes,
                }
                .say();
                if quick {
                    self.finish_quick_save(id, count, &folder, &notes);
                } else if hidden {
                    self.status.push(TextKey::RecordingExportKeepOrDeleteStatus);
                }
            }
            Err(ExportError::Cancelled) => {
                take.view = ExportView::Setup;
                self.status = TextKey::RecordingExportCancelledStatus.into();
                take.notice = Some(self.status.clone());
            }
            Err(ExportError::Exists(files)) => {
                take.view = ExportView::Setup;
                take.replace = files;
                self.status = TextKey::RecordingExportExistsStatus.into();
            }
            Err(ExportError::Failed(error)) => {
                self.status = say::RecordingExportStoppedStatus { error: &error }.say();
                take.view = ExportView::Failed(error);
            }
        }
        // The export thread broke down. The files are on the drive, so the next start has them.
        if self.recording == RecordingUi::Pending(id) && self.engine.waiting_recording(id).is_none()
        {
            self.recording = RecordingUi::Idle;
            self.take_export = None;
            if self.export_window_open() {
                self.close_editor();
            }
            self.status = TextKey::RecordingExportUnexpectedStatus.into();
        }
    }

    /// Every file passed its check. The original goes only if they are all still there.
    fn finish_quick_save(&mut self, id: u64, count: usize, folder: &str, notes: &Text) {
        let locale = self.settings.locale;
        let Some(take) = self.take_export_mut() else {
            return;
        };
        let gone = take.drop_missing();
        if !gone.is_empty() || take.warning(locale).is_some() {
            self.status = say::RecordingExportQuickKeptStatus {
                files: gone.join(", "),
            }
            .say();
            return;
        }
        match self.engine.discard_recording(id) {
            Ok(()) => {
                self.forget_take();
                self.status = say::RecordingExportQuickDoneStatus {
                    count,
                    folder,
                    notes,
                }
                .say();
            }
            Err(error) => self.discard_failed(&error),
        }
    }

    /// DELETE ORIGINAL. The button names the action, so nothing asks again.
    pub(crate) fn delete_original(&mut self) {
        let RecordingUi::Pending(id) = self.recording else {
            return;
        };
        let Some(take) = self.take_export.as_deref_mut().filter(|take| take.id == id) else {
            return;
        };
        if !matches!(take.view, ExportView::Done(_)) || take.saved.is_empty() {
            return;
        }
        let gone = take.drop_missing();
        if !gone.is_empty() {
            let (count, files) = (gone.len(), gone.join(", "));
            let notice = say::RecordingExportOriginalKeptFiles { count, files }.say();
            self.status.clone_from(&notice);
            take.notice = Some(notice);
            return;
        }
        let folder = take.folder.display().to_string();
        match self.engine.discard_recording(id) {
            Ok(()) => {
                self.forget_take();
                self.status =
                    say::MessageOriginalRecordingDeletedYourFilesAre { folder: &folder }.say();
            }
            Err(error) => self.discard_failed(&error),
        }
    }

    /// The take is gone, and its window with it.
    pub(super) fn forget_take(&mut self) {
        self.recording = RecordingUi::Idle;
        if self.export_window_open() {
            self.close_editor();
        }
        self.take_export = None;
    }

    pub(super) fn discard_failed(&mut self, error: &str) {
        self.forget_take();
        self.status = say::MessageCouldNotDeleteTheRecordingSlktr {
            error: sentence(error),
        }
        .say();
    }

    pub(crate) fn choose_export_folder(&mut self, tx: &mut Tx) {
        let Some(take) = self.take_export.as_ref() else {
            return;
        };
        let id = take.id;
        let options = rune::FileDialogOptions {
            title: TextKey::RecordingExportChooseFolder
                .text(self.settings.locale)
                .into(),
            directory: Some(take.folder.clone()),
            ..Default::default()
        };
        tx.open_folder(options, move |state: &mut State, result, _| {
            let Some(take) = state.take_export_mut().filter(|take| take.id == id) else {
                return;
            };
            match result {
                Ok(Some(folder)) => {
                    take.folder = folder;
                    take.touched();
                    state.recording_view.space_checked = None;
                }
                Ok(None) => {}
                Err(error) => {
                    take.notice = Some(
                        say::RecordingChooseFolderError {
                            error: error.to_string(),
                        }
                        .say(),
                    )
                }
            }
        });
    }

    pub(crate) fn open_export_folder(&mut self) {
        let Some(take) = self.take_export.as_ref() else {
            return;
        };
        if let Err(error) = show_folder(&take.folder) {
            self.status = say::MessageCouldNotOpenTheFolder {
                error: reason(&error),
            }
            .say();
        }
    }

    /// "about 1.2 GB · 212 GB free", and whether it does not fit.
    pub(crate) fn export_space(&self, take: &TakeExport) -> (String, bool) {
        let needed = take.estimated_bytes();
        let locale = self.settings.locale;
        let needed_text = file_size(needed);
        let estimate = say::RecordingExportEstimate { size: &needed_text }.with(locale);
        let free = self.recording_view.progress.free_bytes;
        let text = match free {
            Some(free) => say::RecordingExportEstimateAndSpace {
                estimate: &estimate,
                free: file_size(free),
            }
            .with(locale),
            None => estimate,
        };
        (text, free.is_some_and(|free| free < needed))
    }
}

/// Puts a made-up take in the export window, for snapshots.
#[cfg(debug_assertions)]
pub(crate) fn stage(state: &mut State, stage: &str, multitrack: bool, sample_rate: u32) {
    use slktr_core::recording::tracklist::{Marker, TrackEntry};
    // 2026-12-31 22:10 in UTC.
    const STARTED: u64 = 1_798_755_000;
    super::local_time::stage(0);
    let rate = u64::from(sample_rate);
    let names = [
        (0, "King Tubby", "Dub Session"),
        (252, "Desik", "SLKTR demo riddim"),
        (527, "Sly & Robbie", "Raw Rewind"),
        (1_051, "", "Ragga Rollers"),
        (1_318, "", "Unknown track"),
        (1_802, "King Tubby", "King Tubby Meets Rockers"),
        (2_084, "Augustus Pablo", "Java Dub"),
        (2_350, "Scientist", "Your Teeth in My Neck"),
        (2_602, "Mad Professor", "Kunta Kinte Dub"),
        (2_871, "Jah Shaka", "Verse 1"),
        (3_130, "Hopeton Brown", "World at War"),
        (3_402, "Lee Perry", "Disco Devil"),
    ];
    let log = TakeLog {
        tracks: names
            .iter()
            .enumerate()
            .map(|(index, (at, artist, title))| TrackEntry {
                start: at * rate,
                end: (at + 200) * rate,
                title: (*title).into(),
                artist: (*artist).into(),
                deck: (index % 2) as u8,
            })
            .collect(),
        markers: [785, 1_580]
            .map(|at| Marker {
                frame: at * rate,
                title: String::new(),
            })
            .into(),
    };
    let source = TakeSource {
        path: PathBuf::from("staged.wav"),
        format: TakeFormat {
            sample_rate,
            channels: if multitrack { 6 } else { 2 },
        },
        data_offset: 0,
        frames: 3_754 * rate,
        log: log.clone(),
    };
    let choices = ExportChoices {
        main: if multitrack {
            MainFormat::Flac
        } else {
            MainFormat::Wav24
        },
        mp3: Some(Mp3Preset::Kbps320),
        ..ExportChoices::default()
    };
    let folder = PathBuf::from(if cfg!(windows) {
        r"D:\Recordings"
    } else {
        "/recordings"
    });
    let mut take = TakeExport::new(1, source, STARTED, choices, folder);
    if stage == "mp3only" {
        take.choices.main = MainFormat::Off;
    }
    let (files, audio) = take.planned();
    // The poll shows what the engine has, so the snapshot waits for the first answer.
    state
        .engine
        .check_recording_space(Some(take.folder.clone()));
    for _ in 0..100 {
        if state.engine.recording_space().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    state.recording_view.space_checked = Some(std::time::Instant::now());
    state.recording_view.waiting_seconds = take.seconds();
    state.recording_view.waiting_bytes = take.bytes();
    state.recording = RecordingUi::Pending(1);
    state.status = crate::recording::stop_message(&crate::audio::engine::StoppedTake {
        id: Some(1),
        seconds: 3_754.0,
        bytes: 0,
        lost_seconds: 0.0,
        reason: crate::audio::engine::StopReason::User,
        error: None,
    });
    let mut open = true;
    match stage {
        "tracklist" => take.page = ExportPage::Tracklist,
        "replace" => take.replace = files.into_iter().take(2).collect(),
        "running" | "hidden" => {
            take.running = files.into_iter().take(audio).collect();
            take.control = Some(Arc::new(ExportControl::staged(460, 2)));
            take.view = ExportView::Running;
            state.recording = RecordingUi::Exporting(1);
            state.status = TextKey::RecordingExportRunningStatus.into();
            open = stage == "running";
        }
        "failed" => take.view = ExportView::Failed("The drive is full.".into()),
        "done" | "mp3only" | "exported" | "gone" => {
            let full_quality = STEMS
                .into_iter()
                .zip(files.iter().take(audio).cloned())
                .filter(|(_, path)| path.extension().is_some_and(|kind| kind != "mp3"))
                .collect();
            let report = ExportReport {
                full_quality,
                frames: take.source.frames,
                seconds: take.seconds(),
                trimmed_start: 12 * rate,
                trimmed_end: 45 * rate,
                silent: false,
                master_gain_db: None,
                stem_gain_db: multitrack.then_some(-2.3),
                mp3_gain_db: Some(-0.8),
                mp3_fallback: None,
                log,
                files,
            };
            take.running = report.files.iter().take(audio).cloned().collect();
            take.remember(&report);
            take.sizes = report
                .files
                .iter()
                .map(
                    |path| match path.extension().and_then(|kind| kind.to_str()) {
                        Some("wav") => 1_081_152_000,
                        Some("flac") => 512_000_000,
                        Some("mp3") => 150_160_000,
                        _ => 1_600,
                    },
                )
                .collect();
            if stage == "gone" {
                take.notice = Some(
                    "The original was not deleted, because this exported file is gone or changed: \
                     SLKTR 2026-12-31 22-10.wav."
                        .into(),
                );
            }
            take.view = ExportView::Done(Box::new(report));
            open = stage != "exported";
            state.status = say::RecordingExportFinishedStatus {
                count: "8",
                folder: r"D:\Recordings",
                notes: "",
            }
            .say();
            if !open {
                state.status = "Exported and checked 4 files in D:\\Recordings. Press EXPORTED to \
                                keep or delete the original."
                    .into();
            }
        }
        _ => {}
    }
    state.take_export = Some(Box::new(take));
    if open {
        state.open_editor(Editor::Export);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_core::recording::tracklist::{Marker, TrackEntry};

    fn saved(path: &str, full_quality: Option<Stem>) -> SavedFile {
        SavedFile {
            path: path.into(),
            bytes: 1,
            full_quality,
        }
    }

    fn take(channels: u16, sample_rate: u32, log: TakeLog) -> TakeExport {
        let source = TakeSource {
            path: "take.wav".into(),
            format: TakeFormat {
                sample_rate,
                channels,
            },
            data_offset: 0,
            frames: 480_000,
            log,
        };
        TakeExport::new(1, source, 0, ExportChoices::default(), PathBuf::new())
    }

    #[test]
    fn the_warning_names_what_only_the_original_has() {
        let mp3 = saved("a.mp3", None);
        let master = saved("a.wav", Some(Stem::Master));
        let music = saved("b.wav", Some(Stem::MusicOnly));
        let mic = saved("c.flac", Some(Stem::Mic));
        assert_eq!(
            loss_warning(Locale::En, false, std::slice::from_ref(&mp3)).unwrap(),
            "You saved only an MP3. The original is your only full-quality copy."
        );
        assert_eq!(
            loss_warning(Locale::En, false, std::slice::from_ref(&master)),
            None
        );
        assert_eq!(
            loss_warning(Locale::En, true, std::slice::from_ref(&master)).unwrap(),
            "Music Only and Mic are not saved in full quality. Only the original has them."
        );
        assert_eq!(
            loss_warning(Locale::En, true, &[master.clone(), music.clone(), mp3]).unwrap(),
            "Mic is not saved in full quality. Only the original has it."
        );
        // Exports of the same take add up.
        assert_eq!(loss_warning(Locale::En, true, &[master, music, mic]), None);
    }

    #[test]
    fn quick_save_always_makes_full_quality_and_every_track() {
        let last = ExportChoices {
            main: MainFormat::Off,
            mp3: Some(Mp3Preset::V0),
            stems: vec![Stem::Master],
            ..ExportChoices::default()
        };
        let quick = quick_choices(&last, 48_000);
        assert_eq!(quick.main, MainFormat::Wav24);
        assert_eq!(quick.stems, STEMS);
        assert_eq!(
            describe(Locale::En, &quick, true),
            "WAV 24-bit, MP3 V0 · Master, music, mic · CUE, TXT"
        );
        assert_eq!(
            describe(Locale::En, &quick, false),
            "WAV 24-bit, MP3 V0 · Full mix · CUE, TXT"
        );
        // MP3 does not exist at 96 kHz.
        assert_eq!(quick_choices(&last, 96_000).mp3, None);
        let flac = ExportChoices {
            main: MainFormat::Flac,
            ..last
        };
        assert_eq!(quick_choices(&flac, 48_000).main, MainFormat::Flac);
    }

    #[test]
    fn edited_and_left_out_lines_reach_the_tracklist() {
        let track = |start, artist: &str, title: &str| TrackEntry {
            start,
            end: start + 10,
            title: title.into(),
            artist: artist.into(),
            deck: 0,
        };
        let log = TakeLog {
            tracks: vec![
                track(0, "Sly - Robbie", "Rewind"),
                track(20, "", "Unknown"),
                track(40, "X", "Y"),
            ],
            markers: vec![Marker {
                frame: 30,
                title: String::new(),
            }],
        };
        let mut take = take(2, 48_000, log.clone());
        assert_eq!(take.log(), log, "nothing changed");
        assert_eq!(take.counts(), (3, 1));
        take.rows[1].text = TextEdit::new("Scientist - Dub: a - b");
        take.rows[2].text = TextEdit::new("Vinyl");
        take.rows[3].left_out = true;
        let edited = take.log();
        assert_eq!(take.counts(), (2, 1));
        assert_eq!(edited.tracks[0], log.tracks[0]);
        assert_eq!(edited.tracks[1].artist, "Scientist");
        assert_eq!(edited.tracks[1].title, "Dub: a - b");
        assert_eq!(edited.tracks.len(), 2);
        assert_eq!(edited.markers[0].title, "Vinyl");
    }

    #[test]
    fn an_mp3_choice_waits_for_a_take_that_allows_it() {
        let mut take = take(2, 96_000, TakeLog::default());
        take.choices.mp3 = Some(Mp3Preset::Kbps320);
        assert_eq!(take.usable_choices().mp3, None);
        assert_eq!(take.choices.mp3, Some(Mp3Preset::Kbps320));
        assert!(take.mp3_problem().unwrap().contains("96 kHz"));
    }

    /// A take that waits in `own`, exports to `out`, and no user folder.
    struct Waiting {
        root: PathBuf,
        state: State,
    }

    impl Waiting {
        fn new(name: &str, channels: u16) -> Self {
            use slktr_core::recording::{ActiveTake, NewTake};
            let root = std::env::temp_dir().join(format!("slktr-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let own = root.join("own");
            std::fs::create_dir_all(&own).unwrap();
            std::fs::create_dir_all(root.join("out")).unwrap();
            let mut take = ActiveTake::create(NewTake {
                manifest_dir: own.clone(),
                audio_dir: own.clone(),
                format: TakeFormat {
                    sample_rate: 48_000,
                    channels,
                },
            })
            .unwrap();
            take.write(&vec![0.25; 9_600 * usize::from(channels)])
                .unwrap();
            take.checkpoint().unwrap();
            drop(take);
            let mut state = State::new();
            state.settings.recording_folder = Some(root.join("out"));
            state.engine.offer_recordings(&own);
            state.poll_recording();
            assert!(matches!(state.recording, RecordingUi::Pending(_)));
            Self { root, state }
        }

        fn files(&self, folder: &str) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(self.root.join(folder))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        /// Follows the export to its end, as the window does.
        fn finish(&mut self) {
            assert!(
                matches!(self.state.recording, RecordingUi::Exporting(_)),
                "{}",
                self.state.status.en()
            );
            let started = std::time::Instant::now();
            while matches!(self.state.recording, RecordingUi::Exporting(_)) {
                assert!(started.elapsed().as_secs() < 60, "the export hangs");
                std::thread::sleep(std::time::Duration::from_millis(5));
                self.state.poll_recording();
            }
        }

        fn take(&mut self) -> &mut TakeExport {
            self.state.take_export_mut().expect("a take")
        }

        fn kept(&self) -> bool {
            !self.files("own").is_empty() && matches!(self.state.recording, RecordingUi::Pending(_))
        }
    }

    impl Drop for Waiting {
        fn drop(&mut self) {
            self.state.engine.stop_recording();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn quick_save_makes_every_track_and_only_then_deletes_the_original() {
        let mut test = Waiting::new("quick-save", 6);
        test.state.settings.record_quick_save = true;
        test.state.settings.record_export = ExportChoices {
            main: MainFormat::Off,
            mp3: Some(Mp3Preset::V0),
            stems: vec![Stem::Master],
            ..ExportChoices::default()
        };
        test.state.toggle_recording();
        assert!(!test.state.export_window_open());
        test.finish();
        assert_eq!(test.state.recording, RecordingUi::Idle);
        assert!(test.files("own").is_empty(), "the original is deleted");
        let made = test.files("out");
        for end in ["wav", "mp3"] {
            assert_eq!(made.iter().filter(|name| name.ends_with(end)).count(), 3);
        }
        assert!(test.state.status.en().contains("The original is deleted"));
    }

    #[test]
    fn a_missing_mp3_program_is_named_before_and_after_the_export() {
        let mut test = Waiting::new("no-lame", 2);
        let encoder = Mp3Encoder {
            program: Mp3Program::Lame,
            lame: Some(test.root.join("no-lame")),
            ffmpeg: None,
        };
        test.state.encoder_check = EncoderCheck::stage(&encoder, EncoderState::Missing);
        test.state.settings.mp3_encoder = encoder;
        assert!(!test.state.poll_mp3_encoder(true), "nothing to ask again");
        assert_eq!(
            test.state.encoder_problem(Locale::En).unwrap(),
            "LAME not found. Using the built-in encoder."
        );
        test.state.settings.record_quick_save = true;
        test.state.settings.record_export.mp3 = Some(Mp3Preset::V0);
        test.state.toggle_recording();
        test.finish();
        let status = test.state.status.clone();
        let note = "LAME was not found. The built-in encoder made the MP3.";
        assert!(status.en().ends_with(note), "{}", status.en());
        assert!(status.get(Locale::Es).contains("El codificador integrado"));
        assert!(test.files("out").iter().any(|name| name.ends_with(".mp3")));
    }

    #[test]
    fn a_failed_quick_save_keeps_the_original_and_explains_itself() {
        let mut test = Waiting::new("quick-save-fails", 2);
        test.state.settings.record_quick_save = true;
        // A file where the folder should be.
        let blocked = test.root.join("blocked");
        std::fs::write(&blocked, "x").unwrap();
        test.state.settings.recording_folder = Some(blocked);
        test.state.toggle_recording();
        test.finish();
        assert!(test.kept());
        assert!(test.state.status.en().contains("still waiting"));
        // SAVE now shows what went wrong instead of trying the same again.
        test.state.toggle_recording();
        assert!(test.state.export_window_open());
        assert!(matches!(test.take().view, ExportView::Failed(_)));
    }

    #[test]
    fn a_hidden_export_refuses_the_rest_and_the_original_needs_every_file() {
        let mut test = Waiting::new("hidden-export", 2);
        let RecordingUi::Pending(id) = test.state.recording else {
            unreachable!()
        };
        test.state.toggle_recording();
        assert!(test.state.export_window_open());
        test.state.start_export();
        test.state.close_editor();
        assert_eq!(test.state.recording, RecordingUi::Exporting(id));

        test.state.toggle_recording();
        assert!(test.state.status.en().contains("still exporting"), "REC");
        assert!(test.state.record_start().is_err());
        assert!(!test.state.export_window_open(), "no window over the mix");
        test.state.ask_discard_take(id);
        assert!(test.state.status.en().contains("Cancel the export"), "×");
        assert!(test.state.modal.is_none());
        test.state.start_export();
        test.state.delete_original();
        assert_eq!(test.state.recording, RecordingUi::Exporting(id));

        test.finish();
        assert!(test.state.status.en().contains("EXPORTED"));
        assert!(test.kept());

        // One file is gone, so the original stays.
        test.state.open_export(id);
        assert!(matches!(test.take().view, ExportView::Done(_)));
        assert_eq!(test.take().warning(Locale::En), None);
        let wav = test.take().saved[0].path.clone();
        std::fs::remove_file(&wav).unwrap();
        test.state.delete_original();
        assert!(test.kept());
        let notice = test.take().notice.clone().unwrap();
        assert!(
            notice
                .en()
                .contains(&*wav.file_name().unwrap().to_string_lossy())
        );

        // EXPORT MORE makes it again. The tracklist files exist, so it asks to replace them.
        test.state.export_more();
        test.state.start_export();
        assert!(!test.take().replace.is_empty());
        test.state.start_export();
        test.finish();
        test.state.delete_original();
        assert_eq!(test.state.recording, RecordingUi::Idle);
        assert!(test.files("own").is_empty());
        assert!(wav.exists());
        assert!(!test.state.export_window_open());
    }

    #[test]
    fn export_more_clears_the_warning_about_an_mp3_only_export() {
        let mut test = Waiting::new("export-more", 2);
        test.state.toggle_recording();
        let take = test.take();
        take.choices.main = MainFormat::Off;
        take.choices.mp3 = Some(Mp3Preset::Kbps320);
        test.state.start_export();
        test.finish();
        assert_eq!(
            test.take().warning(Locale::En).unwrap(),
            "You saved only an MP3. The original is your only full-quality copy."
        );
        test.state.export_more();
        let take = test.take();
        take.choices = ExportChoices {
            tracklist: slktr_core::recording::export::TracklistFiles {
                cue: false,
                txt: false,
                json: false,
            },
            ..ExportChoices::default()
        };
        test.state.start_export();
        test.finish();
        assert_eq!(test.take().warning(Locale::En), None);
        assert!(test.kept());
    }
}

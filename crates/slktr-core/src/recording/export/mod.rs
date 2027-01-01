//! Makes finished files from a take: WAV, FLAC and MP3.
//!
//! The take is read in blocks. Every file is written under a temporary name and read back, and
//! only when all of them are right do they get their real names.

mod encoder;
mod files;
mod flac_file;
mod mp3_file;
mod pcm;
#[cfg(test)]
mod tests;
mod wave;

use super::TakeFormat;
use super::session;
use super::tracklist::{self, CueKind, TakeLog};
pub use encoder::{EncoderFallback, EncoderState, Mp3Encoder, Mp3Program};
use files::{Depth, Kind, Output, Staging};
use pcm::{Blocks, Scan};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The largest MP3 overshoot is put right in this many extra tries.
const MP3_RETRIES: u32 = 3;
/// A smaller change of level is not worth a message.
const REPORTED_DB: f64 = -0.01;
/// A gentle export rests as long as it worked, each time it worked this long.
const WORK_SLICE: Duration = Duration::from_millis(20);
/// A slow drive must not add a long rest.
const LONGEST_REST: Duration = Duration::from_millis(100);

/// The full-quality file. It is separate from the MP3.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MainFormat {
    Wav16,
    #[default]
    Wav24,
    Wav32Float,
    /// 24-bit.
    Flac,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mp3Preset {
    #[default]
    Kbps320,
    V0,
}

/// The highest sample after the export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Normalize {
    #[default]
    Off,
    /// -0.3 dBFS
    Minus03,
    /// -1.0 dBFS
    Minus1,
}

/// One stereo pair of a take. A stereo take has only the master.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stem {
    Master,
    MusicOnly,
    Mic,
}

/// Which tracklist files go next to the audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TracklistFiles {
    pub cue: bool,
    pub txt: bool,
    pub json: bool,
}

impl Default for TracklistFiles {
    fn default() -> Self {
        Self {
            cue: true,
            txt: true,
            json: false,
        }
    }
}

/// The choices that SLKTR remembers for the next export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportChoices {
    pub main: MainFormat,
    pub mp3: Option<Mp3Preset>,
    /// A stereo take ignores this and exports its master.
    pub stems: Vec<Stem>,
    pub trim_silence: bool,
    pub normalize: Normalize,
    pub tracklist: TracklistFiles,
}

impl Default for ExportChoices {
    fn default() -> Self {
        Self {
            main: MainFormat::Wav24,
            mp3: None,
            stems: vec![Stem::Master, Stem::MusicOnly, Stem::Mic],
            trim_silence: true,
            normalize: Normalize::Off,
            tracklist: TracklistFiles::default(),
        }
    }
}

pub struct ExportRequest {
    pub folder: PathBuf,
    /// The file name without an extension.
    pub name: String,
    pub choices: ExportChoices,
    /// Makes the MP3 files. The built-in encoder takes over if it is missing or does not work.
    pub encoder: Mp3Encoder,
    /// Replace files with the same names. Ask the user first.
    pub replace: bool,
}

/// Where the audio of a take is. It is only ever read.
#[derive(Clone, Debug)]
pub struct TakeSource {
    pub path: PathBuf,
    pub format: TakeFormat,
    pub data_offset: u64,
    pub frames: u64,
    pub log: TakeLog,
}

/// Shared by the export thread and the UI.
#[derive(Default)]
pub struct ExportControl {
    pub(super) cancel: AtomicBool,
    pub(super) stage: AtomicU8,
    /// Thousandths of the whole job.
    pub(super) progress: AtomicU32,
    /// The audio file in work, as its place in [`planned_files`].
    file: AtomicUsize,
    /// One bit for each audio file that passed its check.
    checked: AtomicU32,
    /// Uses at most half of one processor core, for an export next to live audio.
    gentle: bool,
    /// Lets a test cancel at a known point. Zero is never.
    #[cfg(test)]
    cancel_at: AtomicU32,
}

/// How far one audio file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStage {
    Waiting,
    Writing,
    Checking,
    Checked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportStage {
    Scanning,
    Writing,
    Checking,
}

impl ExportControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// For an export while SLKTR plays. It takes about twice as long.
    pub fn gentle() -> Self {
        Self {
            gentle: true,
            ..Self::default()
        }
    }

    /// A picture of a running export, for snapshots: `file` is in work, and those before it are
    /// checked.
    #[doc(hidden)]
    pub fn staged(thousandths: u32, file: usize) -> Self {
        let control = Self::new();
        control.set_stage(ExportStage::Writing);
        control.progress.store(thousandths, Ordering::Relaxed);
        control.start_file(file);
        (0..file).for_each(|done| control.finish_file(done));
        control
    }

    /// `index` is the place of the audio file in [`planned_files`].
    pub fn file_stage(&self, index: usize) -> FileStage {
        if index < 32 && self.checked.load(Ordering::Relaxed) & (1 << index) != 0 {
            return FileStage::Checked;
        }
        match self.stage() {
            ExportStage::Writing if self.file.load(Ordering::Relaxed) == index => {
                FileStage::Writing
            }
            ExportStage::Checking if self.file.load(Ordering::Relaxed) == index => {
                FileStage::Checking
            }
            _ => FileStage::Waiting,
        }
    }

    fn start_file(&self, index: usize) {
        self.file.store(index, Ordering::Relaxed);
    }

    fn finish_file(&self, index: usize) {
        self.checked.fetch_or(1 << index, Ordering::Relaxed);
    }

    /// The file is made again.
    fn redo_file(&self, index: usize) {
        self.checked.fetch_and(!(1 << index), Ordering::Relaxed);
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// From 0 to 1. It never goes back.
    pub fn progress(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }

    pub fn stage(&self) -> ExportStage {
        match self.stage.load(Ordering::Relaxed) {
            0 => ExportStage::Scanning,
            1 => ExportStage::Writing,
            _ => ExportStage::Checking,
        }
    }

    fn set_stage(&self, stage: ExportStage) {
        self.stage.store(stage as u8, Ordering::Relaxed);
    }
}

/// Counts the work, and stops it after a cancel.
struct Meter<'a> {
    control: &'a ExportControl,
    done: u64,
    total: u64,
    /// When the work since the last rest began.
    working_since: Instant,
}

impl Meter<'_> {
    fn step(&mut self, units: u64) -> Result<(), ExportError> {
        self.done = self.done.saturating_add(units);
        // A second MP3 try is more work than planned, so stop short of the end.
        let thousandths = (self.done.saturating_mul(1000) / self.total.max(1)).min(999) as u32;
        self.control
            .progress
            .fetch_max(thousandths, Ordering::Relaxed);
        #[cfg(test)]
        {
            let at = self.control.cancel_at.load(Ordering::Relaxed);
            if at != 0 && thousandths >= at {
                self.control.cancel();
            }
        }
        if self.control.cancel.load(Ordering::Relaxed) {
            return Err(ExportError::Cancelled);
        }
        let worked = self.working_since.elapsed();
        if self.control.gentle && worked >= WORK_SLICE {
            std::thread::sleep(worked.min(LONGEST_REST));
            self.working_since = Instant::now();
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct ExportReport {
    /// The audio files, then the tracklist files.
    pub files: Vec<PathBuf>,
    /// The WAV or FLAC files among them, and what each one holds.
    pub full_quality: Vec<(Stem, PathBuf)>,
    /// The length of each audio file.
    pub frames: u64,
    pub seconds: f64,
    /// Frames of silence that were cut off.
    pub trimmed_start: u64,
    pub trimmed_end: u64,
    pub silent: bool,
    /// How far the WAV or FLAC master was lowered to prevent clipping.
    pub master_gain_db: Option<f32>,
    /// The same for Music Only and Mic, which share one level.
    pub stem_gain_db: Option<f32>,
    /// The most that any MP3 was lowered to prevent clipping.
    pub mp3_gain_db: Option<f32>,
    /// The chosen MP3 program could not make the files, so the built-in encoder did.
    pub mp3_fallback: Option<EncoderFallback>,
    /// The tracklist of the exported range.
    pub log: TakeLog,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportError {
    Cancelled,
    /// These files are there already, and `replace` was not set.
    Exists(Vec<PathBuf>),
    /// A sentence for the user.
    Failed(String),
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("The export was cancelled."),
            Self::Exists(_) => f.write_str("Files with these names exist already."),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ExportError {}

fn failed(error: &io::Error) -> ExportError {
    ExportError::Failed(session::io_message(error))
}

fn damaged() -> ExportError {
    ExportError::Failed("A written file did not pass its check. Export again.".into())
}

/// Why this take cannot become an MP3, if it cannot.
pub fn mp3_problem(sample_rate: u32) -> Option<String> {
    if matches!(sample_rate, 32_000 | 44_100 | 48_000) {
        return None;
    }
    Some(format!(
        "MP3 supports 32, 44.1 and 48 kHz. This recording is {} kHz. Choose WAV or FLAC.",
        f64::from(sample_rate) / 1000.0
    ))
}

/// Every file that [`export`] would make, audio first. Empty if the choices make no audio.
pub fn planned_files(request: &ExportRequest, channels: u16) -> Vec<PathBuf> {
    let Ok(outputs) = files::outputs(request, channels) else {
        return Vec::new();
    };
    outputs
        .into_iter()
        .map(|output| output.file_name)
        .chain(files::tracklist_names(request).into_iter().flatten())
        .map(|name| request.folder.join(name))
        .collect()
}

/// `request.name`, or the first `name (2)`, `name (3)` and so on for which no file exists.
pub fn unused_name(request: &ExportRequest, channels: u16) -> String {
    let taken = |name: &str| {
        let request = ExportRequest {
            folder: request.folder.clone(),
            name: name.to_owned(),
            choices: request.choices.clone(),
            encoder: Mp3Encoder::default(),
            replace: false,
        };
        planned_files(&request, channels)
            .iter()
            .any(|path| files::taken(path))
    };
    let mut name = request.name.clone();
    let mut number = 2_u32;
    while taken(&name) {
        name = format!("{} ({number})", request.name);
        number += 1;
    }
    name
}

/// A rough upper estimate of the size of the audio files.
pub fn estimated_bytes(source: &TakeSource, choices: &ExportChoices) -> u64 {
    let frames = source.frames;
    let rate = u64::from(source.format.sample_rate.max(1));
    let each: u64 = files::kinds(choices)
        .into_iter()
        .map(|kind| match kind {
            Kind::Wav(Depth::Int16) => frames.saturating_mul(4),
            Kind::Wav(Depth::Int24) => frames.saturating_mul(6),
            Kind::Wav(Depth::Float) => frames.saturating_mul(8),
            // About 60% of 24-bit WAV.
            Kind::Flac => frames.saturating_mul(18) / 5,
            Kind::Mp3(Mp3Preset::Kbps320) => frames.saturating_mul(40_000) / rate,
            // V0 is taken as 260 kbps.
            Kind::Mp3(Mp3Preset::V0) => frames.saturating_mul(32_500) / rate,
        })
        .sum();
    each.saturating_mul(files::stems(choices, source.format.channels).len() as u64)
}

fn decibels(gain: f64) -> f64 {
    20.0 * gain.log10()
}

fn reported(db: f64) -> Option<f32> {
    (db < REPORTED_DB).then_some(db as f32)
}

/// Master has its own level. Music Only and Mic share one, so their balance stays.
fn group(stem: Stem) -> usize {
    usize::from(stem != Stem::Master)
}

struct Job<'a> {
    source: &'a TakeSource,
    control: &'a ExportControl,
    scan: Scan,
    normalize: Normalize,
    /// The highest sample of each group of stems.
    peaks: [f32; 2],
}

impl Job<'_> {
    fn frames(&self) -> u64 {
        self.scan.end - self.scan.start
    }

    fn blocks(&self, stem: Stem) -> Result<Blocks, ExportError> {
        Blocks::open(
            self.source,
            self.scan.start,
            self.scan.end,
            stem as usize * 2,
        )
    }

    /// Writes and checks a WAV or FLAC file, and returns any gain against clipping in dB.
    fn main_file(
        &self,
        output: &Output,
        temp: &Path,
        meter: &mut Meter,
    ) -> Result<f64, ExportError> {
        let ceiling = match output.kind {
            // Room for the dither.
            Kind::Wav(Depth::Int16) => 32_766.0 / 32_768.0,
            Kind::Wav(Depth::Float) => f64::INFINITY,
            _ => 1.0,
        };
        let peak = self.peaks[group(output.stem)];
        let (gain, protective) = pcm::level(peak, self.normalize, ceiling);
        let rate = self.source.format.sample_rate;
        let mut blocks = self.blocks(output.stem)?;
        match output.kind {
            Kind::Wav(depth) => {
                let written = wave::write(
                    temp,
                    depth,
                    rate,
                    self.frames(),
                    gain,
                    &mut blocks,
                    self.control,
                    meter,
                )?;
                wave::check(temp, &written, self.control, meter)?;
            }
            Kind::Flac => {
                let written = flac_file::write(temp, rate, gain, &mut blocks, self.control, meter)?;
                flac_file::check(temp, &written, self.control, meter)?;
            }
            Kind::Mp3(_) => {}
        }
        Ok(if protective { decibels(gain) } else { 0.0 })
    }

    /// Writes the MP3 files of one group at one level, lower again if any of them clips.
    /// Returns how far they were lowered against clipping, in dB.
    fn mp3_files(
        &self,
        files: &[(usize, Stem, Mp3Preset, &Path)],
        program: Option<(Mp3Program, &Path)>,
        meter: &mut Meter,
    ) -> Result<f64, ExportError> {
        let Some(&(_, first, ..)) = files.first() else {
            return Ok(0.0);
        };
        let (mut gain, protective) = pcm::level(self.peaks[group(first)], self.normalize, 1.0);
        let mut lowered = if protective { decibels(gain) } else { 0.0 };
        let rate = self.source.format.sample_rate;
        for _ in 0..=MP3_RETRIES {
            let mut highest = 0.0_f32;
            for &(index, stem, preset, temp) in files {
                self.control.start_file(index);
                let mut blocks = self.blocks(stem)?;
                let settings = encoder::Settings {
                    preset,
                    sample_rate: rate,
                    gain,
                };
                encoder::write_with(program, temp, &settings, &mut blocks, self.control, meter)?;
                // -48 dBFS, the level that counts as sound.
                let heard = self.scan.peaks[stem as usize] >= 0.004;
                let peak = mp3_file::check(temp, rate, self.frames(), heard, self.control, meter)?;
                highest = highest.max(peak);
            }
            if highest <= 1.0 {
                for (index, ..) in files {
                    self.control.finish_file(*index);
                }
                return Ok(lowered);
            }
            let change = -decibels(f64::from(highest)) - 0.1;
            gain *= 10f64.powf(change / 20.0);
            lowered += change;
        }
        Err(ExportError::Failed(
            "The MP3 could not be made without clipping. Choose -1 dBFS or no MP3.".into(),
        ))
    }

    /// Writes all MP3 files with one encoder, and returns the most that any was lowered, in dB.
    fn all_mp3_files(
        &self,
        outputs: &[Output],
        temps: &[PathBuf],
        program: Option<(Mp3Program, &Path)>,
        meter: &mut Meter,
    ) -> Result<f64, ExportError> {
        let mut lowered = 0.0_f64;
        for wanted in 0..2 {
            let files: Vec<(usize, Stem, Mp3Preset, &Path)> = outputs
                .iter()
                .zip(temps)
                .enumerate()
                .filter_map(|(index, (output, temp))| match output.kind {
                    Kind::Mp3(preset) if group(output.stem) == wanted => {
                        Some((index, output.stem, preset, temp.as_path()))
                    }
                    _ => None,
                })
                .collect();
            for (index, ..) in &files {
                self.control.redo_file(*index);
            }
            lowered = lowered.min(self.mp3_files(&files, program, meter)?);
        }
        Ok(lowered)
    }
}

/// Writes one text file and reads it back.
fn write_text(path: &Path, content: &[u8]) -> Result<(), ExportError> {
    let mut file = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| failed(&e))?;
    file.write_all(content).map_err(|e| failed(&e))?;
    file.sync_all().map_err(|e| failed(&e))?;
    drop(file);
    if fs::read(path).map_err(|e| failed(&e))? != content {
        return Err(damaged());
    }
    Ok(())
}

/// Refuses what cannot work, before any file is made.
fn plan(source: &TakeSource, request: &ExportRequest) -> Result<Vec<Output>, ExportError> {
    let channels = source.format.channels;
    let outputs = files::outputs(request, channels).map_err(ExportError::Failed)?;
    if !matches!(channels, 2 | 6) {
        return Err(ExportError::Failed(
            "This recording has a channel layout that cannot be exported.".into(),
        ));
    }
    if source.frames == 0 {
        return Err(ExportError::Failed("This recording has no audio.".into()));
    }
    if request.choices.mp3.is_some()
        && let Some(problem) = mp3_problem(source.format.sample_rate)
    {
        return Err(ExportError::Failed(problem));
    }
    if !request.folder.is_dir() {
        return Err(failed(&io::ErrorKind::NotFound.into()));
    }
    let targets = planned_files(request, channels);
    if let Ok(take) = fs::canonicalize(&source.path)
        && targets
            .iter()
            .any(|target| fs::canonicalize(target).is_ok_and(|target| target == take))
    {
        return Err(ExportError::Failed(
            "Choose another name. This one is the recording itself.".into(),
        ));
    }
    if !request.replace {
        let existing: Vec<PathBuf> = targets
            .into_iter()
            .filter(|target| files::taken(target))
            .collect();
        if !existing.is_empty() {
            return Err(ExportError::Exists(existing));
        }
    }
    Ok(outputs)
}

/// Makes the chosen files from a take. It blocks, so call it on its own thread.
pub fn export(
    source: &TakeSource,
    request: &ExportRequest,
    control: &ExportControl,
) -> Result<ExportReport, ExportError> {
    let outputs = plan(source, request)?;
    control.set_stage(ExportStage::Scanning);
    // Two passes for the scan, then writing and checking of each file.
    let weight: u64 = outputs
        .iter()
        .map(|output| match output.kind {
            Kind::Wav(_) => wave::WRITE_WEIGHT + wave::CHECK_WEIGHT,
            Kind::Flac => flac_file::WRITE_WEIGHT + flac_file::CHECK_WEIGHT,
            Kind::Mp3(_) => mp3_file::WRITE_WEIGHT + mp3_file::CHECK_WEIGHT,
        })
        .sum();
    let mut meter = Meter {
        control,
        done: 0,
        total: source.frames.saturating_mul(2 + weight),
        working_since: Instant::now(),
    };
    meter.step(0)?;
    let scan = pcm::scan(source, request.choices.trim_silence, &mut meter)?;
    // Progress was planned with the whole take; count only what is kept.
    meter.total = source.frames * 2 + (scan.end - scan.start).saturating_mul(weight);

    let mut peaks = [0.0_f32; 2];
    for output in &outputs {
        let group = group(output.stem);
        peaks[group] = peaks[group].max(scan.peaks[output.stem as usize]);
    }
    let job = Job {
        source,
        control,
        scan,
        normalize: request.choices.normalize,
        peaks,
    };

    let mut staging = Staging::default();
    let temps = outputs
        .iter()
        .map(|output| staging.add(request.folder.join(&output.file_name)))
        .collect::<Result<Vec<_>, _>>()?;

    let mut main_db = [0.0_f64; 2];
    for (index, (output, temp)) in outputs.iter().zip(&temps).enumerate() {
        if !matches!(output.kind, Kind::Mp3(_)) {
            control.start_file(index);
            main_db[group(output.stem)] = job.main_file(output, temp, &mut meter)?;
            control.finish_file(index);
        }
    }
    let mut mp3_fallback = None;
    let mut mp3_db = None;
    let chosen = request.encoder.program;
    let found = request.choices.mp3.and_then(|_| request.encoder.find());
    if let Some(EncoderState::Ready(program)) = &found {
        match job.all_mp3_files(&outputs, &temps, Some((chosen, program)), &mut meter) {
            Ok(db) => mp3_db = Some(db),
            Err(ExportError::Cancelled) => return Err(ExportError::Cancelled),
            // A full drive stops the built-in encoder too, and that one says why.
            Err(_) => {}
        }
    }
    let mp3_db = match mp3_db {
        Some(db) => db,
        None => {
            mp3_fallback = found.map(|state| EncoderFallback {
                program: chosen,
                missing: state == EncoderState::Missing,
            });
            job.all_mp3_files(&outputs, &temps, None, &mut meter)?
        }
    };

    let frames = job.frames();
    let rate = source.format.sample_rate;
    let log = source.log.trimmed(job.scan.start, job.scan.end);
    let title = files::clean_name(&request.name);
    let [cue, txt, json] = files::tracklist_names(request);
    if let Some(name) = cue {
        // It names the first audio file: the master, in the main format if there is one.
        let audio = &outputs[0];
        let kind = match audio.kind {
            Kind::Mp3(_) => CueKind::Mp3,
            _ => CueKind::Wave,
        };
        let temp = staging.add(request.folder.join(name))?;
        let sheet = tracklist::cue_sheet(&log, rate, &title, &audio.file_name, kind);
        // The mark tells old players that the names are UTF-8.
        write_text(&temp, format!("\u{feff}{sheet}").as_bytes())?;
    }
    if let Some(name) = txt {
        let temp = staging.add(request.folder.join(name))?;
        write_text(&temp, tracklist::text_list(&log, rate).as_bytes())?;
    }
    if let Some(name) = json {
        let temp = staging.add(request.folder.join(name))?;
        let names: Vec<String> = outputs
            .iter()
            .map(|output| output.file_name.clone())
            .collect();
        let manifest = tracklist::json_manifest(&log, rate, &title, frames, &names);
        write_text(&temp, manifest.as_bytes())?;
    }

    // The last chance to cancel.
    meter.step(0)?;
    let files = staging.commit(request.replace)?;
    control.progress.store(1000, Ordering::Relaxed);
    let full_quality = outputs
        .iter()
        .zip(&files)
        .filter(|(output, _)| !matches!(output.kind, Kind::Mp3(_)))
        .map(|(output, file)| (output.stem, file.clone()))
        .collect();
    Ok(ExportReport {
        files,
        full_quality,
        frames,
        seconds: frames as f64 / f64::from(rate.max(1)),
        trimmed_start: job.scan.start,
        trimmed_end: source.frames - job.scan.end,
        silent: job.scan.silent,
        master_gain_db: reported(main_db[0]),
        stem_gain_db: reported(main_db[1]),
        mp3_gain_db: reported(mp3_db),
        mp3_fallback,
        log,
    })
}

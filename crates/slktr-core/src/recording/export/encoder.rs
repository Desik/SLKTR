//! LAME or FFmpeg as the MP3 encoder, if the user has one of them.
//!
//! They run as programs of their own: SLKTR sends them the sound through a pipe, and they write
//! the temporary file. Nothing of them is part of SLKTR.

use super::mp3_file::{self, WRITE_WEIGHT};
use super::pcm::Blocks;
use super::{ExportControl, ExportError, ExportStage, Meter, Mp3Preset, failed};
use crate::exchange::detect;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// A large program can need some seconds for its first start.
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
/// A program that takes no sound for this long is stopped.
const STALL_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 60 });
const WATCH_INTERVAL: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mp3Program {
    #[default]
    BuiltIn,
    Lame,
    Ffmpeg,
}

impl Mp3Program {
    pub const ALL: [Self; 3] = [Self::BuiltIn, Self::Lame, Self::Ffmpeg];

    /// Its real name. It is the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Self::BuiltIn => "SLKTR",
            Self::Lame => "LAME",
            Self::Ffmpeg => "FFmpeg",
        }
    }
}

/// Which program makes the MP3 files, and where it is if the user chose a file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mp3Encoder {
    pub program: Mp3Program,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lame: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffmpeg: Option<PathBuf>,
}

/// What [`Mp3Encoder::find`] learned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncoderState {
    Ready(PathBuf),
    Missing,
    /// This file is another program, or does not run.
    Wrong(PathBuf),
    /// This FFmpeg was built without an MP3 encoder.
    NoMp3(PathBuf),
}

/// Why the built-in encoder made the MP3 files instead of the chosen program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncoderFallback {
    pub program: Mp3Program,
    /// It was not there. Otherwise it was there and did not work.
    pub missing: bool,
}

impl Mp3Encoder {
    /// The file that the user chose for the active program.
    pub fn chosen(&self) -> Option<&Path> {
        match self.program {
            Mp3Program::BuiltIn => None,
            Mp3Program::Lame => self.lame.as_deref(),
            Mp3Program::Ffmpeg => self.ffmpeg.as_deref(),
        }
    }

    /// Remembers a file for the active program.
    pub fn choose(&mut self, file: PathBuf) {
        match self.program {
            Mp3Program::BuiltIn => {}
            Mp3Program::Lame => self.lame = Some(file),
            Mp3Program::Ffmpeg => self.ffmpeg = Some(file),
        }
    }

    /// Looks for the active program and asks it what it is. It starts the program, so do not call
    /// it on the UI thread. `None` is the built-in encoder.
    pub fn find(&self) -> Option<EncoderState> {
        if self.program == Mp3Program::BuiltIn {
            return None;
        }
        let Some(chosen) = self.chosen() else {
            return Some(find_in(self.program, program_folders()));
        };
        // A name without a folder could start something else with the same name.
        if !chosen.is_absolute() || !chosen.is_file() {
            return Some(EncoderState::Missing);
        }
        Some(ask(self.program, chosen))
    }
}

/// The folders of `PATH`. A Mac app that is not started from a terminal does not get the folders
/// of Homebrew and MacPorts in it.
fn program_folders() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(Into::into));
    }
    folders
}

/// The first program that works, or what is wrong with the first one that is there.
fn find_in(program: Mp3Program, folders: Vec<PathBuf>) -> EncoderState {
    let name = format!(
        "{}{}",
        program.name().to_ascii_lowercase(),
        std::env::consts::EXE_SUFFIX
    );
    let mut problem = None;
    for folder in folders.iter().filter(|folder| folder.is_absolute()) {
        let file = folder.join(&name);
        if !file.is_file() {
            continue;
        }
        match ask(program, &file) {
            ready @ EncoderState::Ready(_) => return ready,
            other => {
                problem.get_or_insert(other);
            }
        }
    }
    problem.unwrap_or(EncoderState::Missing)
}

fn ask(program: Mp3Program, file: &Path) -> EncoderState {
    let question: &[&str] = match program {
        Mp3Program::Ffmpeg => &["-hide_banner", "-encoders"],
        _ => &["--version"],
    };
    let mut command = command(file);
    command.args(question);
    let answer = detect::output_of(command, ANSWER_LIMIT).unwrap_or_default();
    judge(program, file, &String::from_utf8_lossy(&answer))
}

fn judge(program: Mp3Program, file: &Path, answer: &str) -> EncoderState {
    let file = file.to_owned();
    match program {
        Mp3Program::Ffmpeg if answer.contains("libmp3lame") => EncoderState::Ready(file),
        Mp3Program::Ffmpeg if answer.contains("Encoders:") => EncoderState::NoMp3(file),
        // "LAME 64bits version 3.100 (http://lame.sf.net)"
        Mp3Program::Lame if answer.contains("LAME ") && answer.contains("version ") => {
            EncoderState::Ready(file)
        }
        _ => EncoderState::Wrong(file),
    }
}

/// Starts `program` itself, never a shell.
fn command(program: &Path) -> Command {
    #[cfg(test)]
    if let Some(command) = super::tests::fake_command(program) {
        return command;
    }
    Command::new(program)
}

/// The sound comes as 32-bit whole numbers, which both programs read.
fn arguments(
    program: Mp3Program,
    preset: Mp3Preset,
    sample_rate: u32,
    file: &Path,
) -> Vec<OsString> {
    let words = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
    if program == Mp3Program::Ffmpeg {
        let rate = sample_rate.to_string();
        let mut all = words(&[
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "quiet",
            "-y",
            "-f",
            "s32le",
            "-ar",
            &rate,
            "-ac",
            "2",
            "-i",
            "pipe:0",
            "-map_metadata",
            "-1",
            "-c:a",
            "libmp3lame",
        ]);
        all.extend(words(match preset {
            Mp3Preset::Kbps320 => &["-b:a", "320k"],
            Mp3Preset::V0 => &["-q:a", "0"],
        }));
        all.extend(words(&[
            "-id3v2_version",
            "0",
            "-write_xing",
            "1",
            "-f",
            "mp3",
        ]));
        // The word keeps FFmpeg from reading the start of a path as a protocol.
        let mut target = OsString::from("file:");
        target.push(file);
        all.push(target);
        return all;
    }
    // LAME wants kHz.
    let rate = (f64::from(sample_rate) / 1000.0).to_string();
    let mut all = words(&[
        "--silent",
        "-r",
        "-s",
        &rate,
        "--bitwidth",
        "32",
        "--signed",
        "--little-endian",
        // Its manual asks for the number of channels with raw sound. This is joint stereo.
        "-m",
        "j",
    ]);
    all.extend(words(match preset {
        Mp3Preset::Kbps320 => &["-b", "320"],
        Mp3Preset::V0 => &["-V", "0"],
    }));
    all.push("-".into());
    all.push(file.into());
    all
}

fn did_not_work() -> ExportError {
    ExportError::Failed("The MP3 encoder program did not work.".into())
}

/// Stops the program after a cancel, or when it takes no sound and does not end. Ends when the
/// other end of `running` is gone.
fn watch(child: &Mutex<Child>, sent: &AtomicU64, control: &ExportControl, running: &Receiver<()>) {
    let mut last = (sent.load(Ordering::Relaxed), Instant::now());
    while running.recv_timeout(WATCH_INTERVAL) == Err(RecvTimeoutError::Timeout) {
        let now = sent.load(Ordering::Relaxed);
        if now != last.0 {
            last = (now, Instant::now());
        }
        if control.cancel.load(Ordering::Relaxed) || last.1.elapsed() >= STALL_LIMIT {
            let _ = child.lock().unwrap_or_else(PoisonError::into_inner).kill();
            return;
        }
    }
}

/// Everything that decides how one MP3 is made.
pub(super) struct Settings {
    pub(super) preset: Mp3Preset,
    pub(super) sample_rate: u32,
    pub(super) gain: f64,
}

/// Lets the program write the temporary file. The caller checks that file like every other one.
pub(super) fn write(
    (program, file): (Mp3Program, &Path),
    path: &Path,
    settings: &Settings,
    blocks: &mut Blocks,
    control: &ExportControl,
    meter: &mut Meter,
) -> Result<(), ExportError> {
    control.set_stage(ExportStage::Writing);
    let path = std::path::absolute(path).map_err(|e| failed(&e))?;
    let mut command = command(file);
    command
        .args(arguments(
            program,
            settings.preset,
            settings.sample_rate,
            &path,
        ))
        .stdin(Stdio::piped())
        // Nobody reads what it says, so it must not wait for a reader.
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    let mut child = command.spawn().map_err(|_| did_not_work())?;
    let pipe = child.stdin.take();
    let child = Mutex::new(child);
    let sent = AtomicU64::new(0);
    let result = thread::scope(|scope| {
        let (running, ended) = mpsc::channel::<()>();
        scope.spawn(|| {
            let ended = ended;
            watch(&child, &sent, control, &ended);
        });
        let result = pipe
            .ok_or_else(did_not_work)
            .and_then(|pipe| send(pipe, settings.gain, blocks, &sent, meter))
            .and_then(|()| finish(&child));
        drop(running);
        result
    });
    let mut child = child.into_inner().unwrap_or_else(PoisonError::into_inner);
    // Nothing happens if it has ended already.
    let _ = child.kill();
    let _ = child.wait();
    if control.cancel.load(Ordering::Relaxed) {
        return Err(ExportError::Cancelled);
    }
    result?;
    let made = OpenOptions::new()
        .write(true)
        .open(&path)
        .map_err(|e| failed(&e))?;
    made.sync_all().map_err(|e| failed(&e))
}

/// Sends all the sound and closes the pipe.
fn send(
    mut pipe: impl Write,
    gain: f64,
    blocks: &mut Blocks,
    sent: &AtomicU64,
    meter: &mut Meter,
) -> Result<(), ExportError> {
    let mut bytes = Vec::new();
    while let Some(pair) = blocks.next()? {
        bytes.clear();
        for &value in pair {
            // `as` stays within the limits of the type.
            let whole = (f64::from(value) * gain * 2_147_483_648.0).round() as i32;
            bytes.extend_from_slice(&whole.to_le_bytes());
        }
        // The pipe breaks when the program stops early.
        pipe.write_all(&bytes)
            .map_err(|_: io::Error| did_not_work())?;
        sent.fetch_add(1, Ordering::Relaxed);
        meter.step((pair.len() / 2) as u64 * WRITE_WEIGHT)?;
    }
    Ok(())
}

/// Waits for the end. [`watch`] stops a program that does not end.
fn finish(child: &Mutex<Child>) -> Result<(), ExportError> {
    loop {
        let status = child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_wait();
        match status {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(None) => thread::sleep(WATCH_INTERVAL),
            _ => return Err(did_not_work()),
        }
    }
}

/// The encoder for one try: a program, or the built-in one.
pub(super) fn write_with(
    program: Option<(Mp3Program, &Path)>,
    path: &Path,
    settings: &Settings,
    blocks: &mut Blocks,
    control: &ExportControl,
    meter: &mut Meter,
) -> Result<(), ExportError> {
    match program {
        Some(program) => write(program, path, settings, blocks, control, meter),
        None => mp3_file::write(
            path,
            settings.preset,
            settings.sample_rate,
            settings.gain,
            blocks,
            control,
            meter,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_program_is_accepted() {
        let file = Path::new("program");
        let lame = "LAME 64bits version 3.100 (http://lame.sf.net)";
        let ffmpeg = "Encoders:\n V..... = Video\n A....D libmp3lame  libmp3lame MP3";
        let ready = EncoderState::Ready(file.into());
        let wrong = EncoderState::Wrong(file.into());
        assert_eq!(judge(Mp3Program::Lame, file, lame), ready);
        assert_eq!(judge(Mp3Program::Ffmpeg, file, ffmpeg), ready);
        assert_eq!(judge(Mp3Program::Lame, file, ffmpeg), wrong);
        assert_eq!(judge(Mp3Program::Ffmpeg, file, lame), wrong);
        assert_eq!(judge(Mp3Program::Lame, file, ""), wrong);
        assert_eq!(
            judge(Mp3Program::Ffmpeg, file, "Encoders:\n A....D aac  AAC"),
            EncoderState::NoMp3(file.into())
        );
    }

    #[test]
    fn each_program_gets_its_own_words() {
        let words = |program, preset, rate| -> String {
            arguments(program, preset, rate, Path::new("a b.tmp"))
                .iter()
                .map(|word| word.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("|")
        };
        assert_eq!(
            words(Mp3Program::Lame, Mp3Preset::Kbps320, 44_100),
            "--silent|-r|-s|44.1|--bitwidth|32|--signed|--little-endian|-m|j|-b|320|-|a b.tmp"
        );
        assert!(words(Mp3Program::Lame, Mp3Preset::V0, 48_000).contains("-s|48|"));
        let ffmpeg = words(Mp3Program::Ffmpeg, Mp3Preset::V0, 48_000);
        assert!(ffmpeg.contains("-f|s32le|-ar|48000|-ac|2|-i|pipe:0|"));
        assert!(ffmpeg.contains("|-q:a|0|") && ffmpeg.ends_with("|file:a b.tmp"));
    }

    #[test]
    fn a_program_is_found_only_as_a_full_path() {
        let missing = |file: PathBuf| {
            let mut encoder = Mp3Encoder {
                program: Mp3Program::Lame,
                ..Mp3Encoder::default()
            };
            encoder.choose(file);
            assert_eq!(encoder.find(), Some(EncoderState::Missing));
        };
        missing("lame".into());
        missing(std::env::temp_dir().join("slktr-no-such-program"));
        // A folder is not a program.
        missing(std::env::temp_dir());
        assert_eq!(
            find_in(Mp3Program::Lame, vec![PathBuf::new(), ".".into()]),
            EncoderState::Missing
        );
        assert_eq!(Mp3Encoder::default().find(), None);
    }

    #[test]
    fn settings_survive_a_round_trip_and_an_empty_file() {
        let encoder: Mp3Encoder = serde_json::from_str("{}").unwrap();
        assert_eq!(encoder, Mp3Encoder::default());
        let text = r#"{"program":"ffmpeg","ffmpeg":"x"}"#;
        let encoder: Mp3Encoder = serde_json::from_str(text).unwrap();
        assert_eq!(encoder.chosen(), Some(Path::new("x")));
        assert_eq!(serde_json::to_string(&encoder).unwrap(), text);
    }
}

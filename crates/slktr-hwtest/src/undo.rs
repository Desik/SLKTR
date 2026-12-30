//! The undo list: what the suite changed, written before each change.

use crate::live::{App, AppError};
use crate::store::Store;
use serde::{Deserialize, Serialize};
use slktr_ipc::protocol::{AudioSetParams, IsolatorMode};

const UNDO_FILE: &str = "undo.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum UndoEntry {
    IsolatorMode {
        before: IsolatorMode,
        after: IsolatorMode,
    },
    Pickup {
        before: bool,
        after: bool,
    },
    /// Buffer size in frames. `device` is the output it belongs to.
    Buffer {
        before: u32,
        after: u32,
        device: Option<String>,
    },
    /// The suite's own music folder and its library rows. `folder` is where it is now.
    TestTracks {
        folder: String,
    },
}

fn isolator_label(mode: IsolatorMode) -> &'static str {
    match mode {
        IsolatorMode::SoundSystem => "Sound System",
        IsolatorMode::Club => "Club",
        IsolatorMode::Standard => "Standard",
    }
}

fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

fn device_text(device: &Option<String>) -> &str {
    device
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("System Default")
}

fn normalize_device(device: &Option<String>) -> Option<String> {
    let name = device.as_deref()?.trim();
    if name.is_empty()
        || name.eq_ignore_ascii_case("default")
        || name.eq_ignore_ascii_case("system default")
    {
        return None;
    }
    Some(name.to_lowercase())
}

fn same_device(a: &Option<String>, b: &Option<String>) -> bool {
    normalize_device(a) == normalize_device(b)
}

impl UndoEntry {
    /// e.g. `Sound buffer: now 64, before 256`.
    pub fn describe(&self) -> String {
        match self {
            Self::IsolatorMode { before, after } => format!(
                "Isolator mode: now {}, before {}",
                isolator_label(*after),
                isolator_label(*before)
            ),
            Self::Pickup { before, after } => {
                format!("Pickup: now {}, before {}", on_off(*after), on_off(*before))
            }
            Self::Buffer {
                before,
                after,
                device,
            } => {
                if normalize_device(device).is_some() {
                    format!(
                        "Sound buffer on {}: now {after}, before {before}",
                        device_text(device)
                    )
                } else {
                    format!("Sound buffer: now {after}, before {before}")
                }
            }
            Self::TestTracks { folder } => format!("Test tracks: {folder}"),
        }
    }

    fn same_kind(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::IsolatorMode { .. }, Self::IsolatorMode { .. }) => true,
            (Self::Pickup { .. }, Self::Pickup { .. }) => true,
            (Self::Buffer { device: a, .. }, Self::Buffer { device: b, .. }) => same_device(a, b),
            (Self::TestTracks { .. }, Self::TestTracks { .. }) => true,
            _ => false,
        }
    }

    /// True when `before` and `after` are equal, so the entry changes nothing.
    fn is_noop(&self) -> bool {
        match self {
            Self::IsolatorMode { before, after } => before == after,
            Self::Pickup { before, after } => before == after,
            Self::Buffer { before, after, .. } => before == after,
            Self::TestTracks { .. } => false,
        }
    }

    /// True when `newer` carries on from this entry: it starts where this one ended, or it says
    /// that a change was not made. Otherwise someone else changed the value in between, and
    /// `newer.before` is the DJ's own setting.
    fn continued_by(&self, newer: &Self) -> bool {
        newer.is_noop()
            || match (self, newer) {
                (Self::IsolatorMode { after, .. }, Self::IsolatorMode { before, .. }) => {
                    after == before
                }
                (Self::Pickup { after, .. }, Self::Pickup { before, .. }) => after == before,
                (Self::Buffer { after, .. }, Self::Buffer { before, .. }) => after == before,
                _ => true,
            }
    }

    /// Keeps the first `before` and takes the newest `after` (or newest folder).
    fn merged_with(self, newer: Self) -> Self {
        match (self, newer) {
            (Self::IsolatorMode { before, .. }, Self::IsolatorMode { after, .. }) => {
                Self::IsolatorMode { before, after }
            }
            (Self::Pickup { before, .. }, Self::Pickup { after, .. }) => {
                Self::Pickup { before, after }
            }
            (
                Self::Buffer { before, device, .. },
                Self::Buffer {
                    after,
                    device: newer_device,
                    ..
                },
            ) => Self::Buffer {
                before,
                after,
                device: newer_device.or(device),
            },
            (Self::TestTracks { .. }, Self::TestTracks { folder }) => Self::TestTracks { folder },
            (first, _) => first,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Restored {
    /// Put back, or already as before.
    Done(UndoEntry),
    /// Someone changed it after the test. Ask, then call [`UndoList::restore`] with `overwrite`.
    ChangedSince {
        entry: UndoEntry,
        now: String,
    },
    Failed {
        entry: UndoEntry,
        reason: String,
    },
}

pub struct UndoList<'a> {
    store: &'a Store,
}

impl<'a> UndoList<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    pub fn pending(&self) -> Result<Vec<UndoEntry>, String> {
        Ok(self
            .store
            .read_json::<Vec<UndoEntry>>(UNDO_FILE)?
            .unwrap_or_default())
    }

    fn save_pending(&self, entries: &[UndoEntry]) -> Result<(), String> {
        self.store.write_json(UNDO_FILE, &entries.to_vec())
    }

    /// Call before the change, with the value as it is now. A second change of the same thing
    /// keeps the first `before`, unless the value was changed by someone else in between.
    pub fn record(&self, entry: UndoEntry) -> Result<(), String> {
        let mut entries = self.pending()?;
        if let Some(slot) = entries.iter_mut().find(|old| old.same_kind(&entry)) {
            *slot = if slot.continued_by(&entry) {
                slot.clone().merged_with(entry)
            } else {
                entry
            };
        } else {
            entries.push(entry);
        }
        self.save_pending(&entries)
    }

    /// Puts everything back that nobody changed since. Entries that could not be restored stay.
    pub fn restore(&self, app: &mut dyn App, overwrite: bool) -> Result<Vec<Restored>, AppError> {
        let entries = self.pending().map_err(AppError::Other)?;
        let mut kept: Vec<UndoEntry> = Vec::new();
        let mut done: Vec<Restored> = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            match restore_one(self.store, app, entry.clone(), overwrite) {
                Ok(Restored::Done(entry)) => done.push(Restored::Done(entry)),
                Ok(other) => {
                    kept.push(entry.clone());
                    done.push(other);
                }
                Err(error) => {
                    // Keep this entry and every entry not looked at yet.
                    kept.push(entry.clone());
                    kept.extend(entries[index + 1..].iter().cloned());
                    let _ = self.save_pending(&kept);
                    return Err(error);
                }
            }
        }
        self.save_pending(&kept).map_err(AppError::Other)?;
        Ok(done)
    }

    /// The DJ keeps things as they are.
    pub fn forget(&self) -> Result<(), String> {
        // Read first, so a damaged undo file is kept under another name and reported.
        let _ = self.pending()?;
        let path = self.store.dir().join(UNDO_FILE);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("could not remove {}: {error}", path.display())),
        }
    }
}

fn not_running_or_too_old(error: AppError) -> Result<(), AppError> {
    match error {
        error @ (AppError::NotRunning | AppError::TooOld) => Err(error),
        _ => Ok(()),
    }
}

fn restore_one(
    store: &Store,
    app: &mut dyn App,
    entry: UndoEntry,
    overwrite: bool,
) -> Result<Restored, AppError> {
    // A change that was never made leaves nothing to put back, whatever the value is now.
    if entry.is_noop() {
        return Ok(Restored::Done(entry));
    }
    match entry.clone() {
        UndoEntry::IsolatorMode { before, after } => {
            let current = app.isolator_mode()?;
            if current == before {
                return Ok(Restored::Done(entry));
            }
            if current != after && !overwrite {
                return Ok(Restored::ChangedSince {
                    entry,
                    now: isolator_label(current).to_owned(),
                });
            }
            if let Err(error) = app.set_isolator_mode(before) {
                not_running_or_too_old(error.clone())?;
                return Ok(Restored::Failed {
                    entry,
                    reason: error.to_string(),
                });
            }
            let now = app.isolator_mode()?;
            if now == before {
                Ok(Restored::Done(entry))
            } else {
                Ok(Restored::Failed {
                    entry,
                    reason: format!(
                        "SLKTR reports {} after putting it back.",
                        isolator_label(now)
                    ),
                })
            }
        }
        UndoEntry::Pickup { before, after } => {
            let current = app.midi_status()?.soft_takeover;
            if current == before {
                return Ok(Restored::Done(entry));
            }
            if current != after && !overwrite {
                return Ok(Restored::ChangedSince {
                    entry,
                    now: on_off(current).to_owned(),
                });
            }
            if let Err(error) = app.set_pickup(before) {
                not_running_or_too_old(error.clone())?;
                return Ok(Restored::Failed {
                    entry,
                    reason: error.to_string(),
                });
            }
            let now = app.midi_status()?.soft_takeover;
            if now == before {
                Ok(Restored::Done(entry))
            } else {
                Ok(Restored::Failed {
                    entry,
                    reason: format!(
                        "SLKTR reports pickup {} after putting it back.",
                        on_off(now)
                    ),
                })
            }
        }
        UndoEntry::Buffer {
            before,
            after,
            device,
        } => {
            let status = app.status()?;
            let Some(audio) = status.audio else {
                return Ok(Restored::Failed {
                    entry,
                    reason: "SLKTR did not report its sound output.".to_owned(),
                });
            };
            let same_output = same_device(&audio.output, &device);
            let current = audio.buffer_frames;
            if !same_output {
                if !overwrite {
                    let now = match current {
                        Some(frames) => {
                            format!("{frames} frames on {}", device_text(&audio.output))
                        }
                        None => format!("unknown buffer on {}", device_text(&audio.output)),
                    };
                    return Ok(Restored::ChangedSince { entry, now });
                }
            } else if current == Some(before) {
                return Ok(Restored::Done(entry));
            } else if current != Some(after) && !overwrite {
                return Ok(Restored::ChangedSince {
                    entry,
                    now: match current {
                        Some(frames) => format!("{frames} frames"),
                        None => "unknown buffer".to_owned(),
                    },
                });
            }
            let params = AudioSetParams {
                buffer_frames: Some(before),
                ..AudioSetParams::default()
            };
            if let Err(error) = app.set_audio(&params) {
                not_running_or_too_old(error.clone())?;
                return Ok(Restored::Failed {
                    entry,
                    reason: error.to_string(),
                });
            }
            let status = app.status()?;
            let Some(audio) = status.audio else {
                return Ok(Restored::Failed {
                    entry,
                    reason: "SLKTR did not report its sound output after the change.".to_owned(),
                });
            };
            if audio.buffer_frames == Some(before) {
                Ok(Restored::Done(entry))
            } else {
                let now = audio.buffer_frames.map_or_else(
                    || "no buffer".to_owned(),
                    |frames| format!("{frames} frames"),
                );
                Ok(Restored::Failed {
                    entry,
                    reason: format!("SLKTR reports {now} after putting the buffer back."),
                })
            }
        }
        UndoEntry::TestTracks { ref folder } => {
            match crate::sandbox::restore_cleanup(store, app, folder) {
                Ok(()) => Ok(Restored::Done(entry)),
                Err(reason) => Ok(Restored::Failed { entry, reason }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_ipc::protocol::{
        AppMode, AppStatusResult, AudioDevicesResult, AudioStatusResult, ConsoleKind, DeckId,
        DeckSource, DeckStatusResult, DvsStatusResult, DvsTelemetryResult, HotplugState,
        LayoutKind, MidiMonitorResult, MidiStatusResult, MidiTargetsResult,
    };
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "slktr-hwtest-undo-{tag}-{}-{id}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn deck(id: DeckId) -> DeckStatusResult {
        DeckStatusResult {
            deck: id,
            source: DeckSource::File,
            loading: false,
            is_playing: false,
            playhead_samples: 0,
            playhead_seconds: 0.0,
            sample_rate: 48_000,
            duration_seconds: 0.0,
            playback_rate: 1.0,
            bpm: None,
            key: None,
            title: None,
            artist: None,
            path_key: None,
            loop_active: false,
            loop_beats: None,
            sync: false,
            master: false,
            quantize: false,
            load_error: None,
            dvs: None,
            mixer: None,
        }
    }

    struct FakeApp {
        running: bool,
        isolator: IsolatorMode,
        pickup: bool,
        buffer: Option<u32>,
        output: Option<String>,
        last_audio: Option<AudioSetParams>,
        refuse_audio: Option<String>,
    }

    impl FakeApp {
        fn new() -> Self {
            Self {
                running: true,
                isolator: IsolatorMode::SoundSystem,
                pickup: false,
                buffer: Some(256),
                output: Some("Studio Interface".into()),
                last_audio: None,
                refuse_audio: None,
            }
        }
    }

    impl App for FakeApp {
        fn now_ms(&mut self) -> u64 {
            1_798_502_340_000
        }

        fn status(&mut self) -> Result<AppStatusResult, AppError> {
            if !self.running {
                return Err(AppError::NotRunning);
            }
            let audio = AudioStatusResult {
                running: true,
                output: self.output.clone(),
                output_id: None,
                system_default: None,
                engine_sample_rate: 48_000,
                device_sample_rate: 48_000,
                buffer_frames: self.buffer,
                output_latency_ms: None,
                full_duplex: false,
                booth_gain_db: 0.0,
                routes: Vec::new(),
                inputs: Vec::new(),
                hotplug: HotplugState::Ready,
                device_generation: 1,
                xruns: 0,
                last_error: None,
            };
            Ok(AppStatusResult {
                version: "0.2.2".into(),
                pid: 1,
                mode: AppMode {
                    console: ConsoleKind::Dj,
                    layout: LayoutKind::DualDeck,
                },
                tooltip_mode: Default::default(),
                locale: Default::default(),
                audio_running: true,
                master_deck: None,
                crossfader: 0.0,
                deck_a: deck(DeckId::A),
                deck_b: deck(DeckId::B),
                mic: None,
                fx: None,
                audio: Some(audio),
                update: None,
                built: None,
                recording: None,
                auto_dj: None,
                enter_deck: None,
                cue_split: None,
            })
        }

        fn isolator_mode(&mut self) -> Result<IsolatorMode, AppError> {
            if !self.running {
                return Err(AppError::NotRunning);
            }
            Ok(self.isolator)
        }

        fn audio_devices(&mut self) -> Result<AudioDevicesResult, AppError> {
            Ok(AudioDevicesResult {
                generation: 1,
                devices: Vec::new(),
            })
        }

        fn dvs_status(&mut self) -> Result<DvsStatusResult, AppError> {
            Err(AppError::Other("not needed in this test".into()))
        }

        fn dvs_telemetry(&mut self, _deck: DeckId) -> Result<DvsTelemetryResult, AppError> {
            Err(AppError::Other("not needed in this test".into()))
        }

        fn midi_status(&mut self) -> Result<MidiStatusResult, AppError> {
            if !self.running {
                return Err(AppError::NotRunning);
            }
            Ok(MidiStatusResult {
                input_port: None,
                wanted_input_port: None,
                input_status: String::new(),
                output_port: None,
                wanted_output_port: None,
                output_status: String::new(),
                feedback_enabled: false,
                soft_takeover: self.pickup,
                active_preset: String::new(),
                binding_count: 0,
                led_rule_count: 0,
                dropped_in: 0,
                dropped_out: 0,
                learn_active: false,
            })
        }

        fn midi_targets(&mut self) -> Result<MidiTargetsResult, AppError> {
            Ok(MidiTargetsResult {
                targets: Vec::new(),
            })
        }

        fn midi_monitor(&mut self, _after: Option<u64>) -> Result<MidiMonitorResult, AppError> {
            panic!("the undo list never asks for the MIDI monitor")
        }

        fn set_isolator_mode(&mut self, mode: IsolatorMode) -> Result<(), AppError> {
            if !self.running {
                return Err(AppError::NotRunning);
            }
            self.isolator = mode;
            Ok(())
        }

        fn set_pickup(&mut self, on: bool) -> Result<(), AppError> {
            if !self.running {
                return Err(AppError::NotRunning);
            }
            self.pickup = on;
            Ok(())
        }

        fn set_audio(&mut self, params: &AudioSetParams) -> Result<(), AppError> {
            if !self.running {
                return Err(AppError::NotRunning);
            }
            if let Some(reason) = &self.refuse_audio {
                return Err(AppError::Refused(reason.clone()));
            }
            self.last_audio = Some(params.clone());
            if let Some(frames) = params.buffer_frames {
                self.buffer = Some(frames);
            }
            Ok(())
        }

        fn reload_library(&mut self) -> Result<(), AppError> {
            Ok(())
        }
    }

    fn undo(store: &Store) -> UndoList<'_> {
        UndoList::new(store)
    }

    #[test]
    fn recorded_changes_survive_a_crash_merge_and_restore() {
        // Record writes the file before returning so a crash still restores.
        {
            let temp = TempDir::new("crash");
            let dir = temp.path().join("tests");
            {
                let store = Store::open(&dir).unwrap();
                undo(&store)
                    .record(UndoEntry::IsolatorMode {
                        before: IsolatorMode::SoundSystem,
                        after: IsolatorMode::Club,
                    })
                    .unwrap();
                let written = std::fs::read_to_string(dir.join(UNDO_FILE)).unwrap();
                assert!(written.contains("isolator_mode"), "{written}");
                // The change is never made: dropping the store here is the crash.
            }
            let store = Store::open(&dir).unwrap();
            let pending = undo(&store).pending().unwrap();
            assert_eq!(pending.len(), 1);
            let mut app = FakeApp::new();
            app.isolator = IsolatorMode::Club;
            let restored = undo(&store).restore(&mut app, false).unwrap();
            assert!(matches!(restored.as_slice(), [Restored::Done(_)]));
            assert_eq!(app.isolator, IsolatorMode::SoundSystem);
            assert!(undo(&store).pending().unwrap().is_empty());
        }
        // Second record of the same kind keeps the first before and updates after.
        {
            let temp = TempDir::new("merge");
            let store = Store::open(temp.path()).unwrap();
            let list = undo(&store);
            list.record(UndoEntry::IsolatorMode {
                before: IsolatorMode::SoundSystem,
                after: IsolatorMode::Club,
            })
            .unwrap();
            list.record(UndoEntry::IsolatorMode {
                before: IsolatorMode::Club,
                after: IsolatorMode::Standard,
            })
            .unwrap();
            list.record(UndoEntry::Buffer {
                before: 256,
                after: 64,
                device: Some("Studio Interface".into()),
            })
            .unwrap();
            list.record(UndoEntry::Buffer {
                before: 64,
                after: 128,
                device: Some("studio interface".into()),
            })
            .unwrap();
            list.record(UndoEntry::Buffer {
                before: 512,
                after: 64,
                device: Some("Other Interface".into()),
            })
            .unwrap();
            let pending = list.pending().unwrap();
            assert_eq!(
                pending,
                vec![
                    UndoEntry::IsolatorMode {
                        before: IsolatorMode::SoundSystem,
                        after: IsolatorMode::Standard,
                    },
                    UndoEntry::Buffer {
                        before: 256,
                        after: 128,
                        device: Some("studio interface".into()),
                    },
                    UndoEntry::Buffer {
                        before: 512,
                        after: 64,
                        device: Some("Other Interface".into()),
                    },
                ]
            );
        }
        // A value the DJ changed in between becomes the new `before`; a change that was not made
        // keeps the first one and leaves nothing to overwrite.
        {
            let temp = TempDir::new("stale");
            let store = Store::open(temp.path()).unwrap();
            let list = undo(&store);
            let pickup = |before, after| UndoEntry::Pickup { before, after };
            let buffer = |before, after| UndoEntry::Buffer {
                before,
                after,
                device: None,
            };
            list.record(buffer(256, 64)).unwrap();
            list.record(buffer(512, 64)).unwrap();
            assert_eq!(list.pending().unwrap(), vec![buffer(512, 64)]);
            list.record(buffer(64, 128)).unwrap();
            list.record(buffer(64, 64)).unwrap();
            assert_eq!(list.pending().unwrap(), vec![buffer(512, 64)]);
            list.forget().unwrap();
            list.record(pickup(false, true)).unwrap();
            list.record(pickup(false, false)).unwrap();
            let mut app = FakeApp::new();
            app.pickup = true;
            let restored = list.restore(&mut app, false).unwrap();
            assert!(matches!(restored.as_slice(), [Restored::Done(_)]));
            assert!(app.pickup);
        }
        // Restore puts back the old value when the current value is still the tests.
        {
            let temp = TempDir::new("restore");
            let store = Store::open(temp.path()).unwrap();
            let list = undo(&store);
            list.record(UndoEntry::IsolatorMode {
                before: IsolatorMode::SoundSystem,
                after: IsolatorMode::Club,
            })
            .unwrap();
            list.record(UndoEntry::Pickup {
                before: false,
                after: true,
            })
            .unwrap();
            list.record(UndoEntry::Buffer {
                before: 256,
                after: 64,
                device: Some("Studio Interface".into()),
            })
            .unwrap();
            let mut app = FakeApp::new();
            app.isolator = IsolatorMode::Club;
            app.pickup = true;
            app.buffer = Some(64);
            let restored = list.restore(&mut app, false).unwrap();
            assert_eq!(restored.len(), 3);
            assert!(
                restored
                    .iter()
                    .all(|item| matches!(item, Restored::Done(_)))
            );
            assert_eq!(app.isolator, IsolatorMode::SoundSystem);
            assert!(!app.pickup);
            assert_eq!(app.buffer, Some(256));
            let params = app.last_audio.as_ref().unwrap();
            assert_eq!(params.buffer_frames, Some(256));
            assert_eq!(params.force, None);
            assert!(list.pending().unwrap().is_empty());
        }
    }

    #[test]
    fn restore_never_overwrites_unasked_or_loses_an_entry() {
        // Restore when the value was changed later asks first and can overwrite.
        {
            let temp = TempDir::new("changed");
            let store = Store::open(temp.path()).unwrap();
            let list = undo(&store);
            list.record(UndoEntry::IsolatorMode {
                before: IsolatorMode::SoundSystem,
                after: IsolatorMode::Club,
            })
            .unwrap();
            let mut app = FakeApp::new();
            app.isolator = IsolatorMode::Standard;
            let restored = list.restore(&mut app, false).unwrap();
            match restored.as_slice() {
                [Restored::ChangedSince { now, .. }] => assert_eq!(now, "Standard"),
                other => panic!("expected ChangedSince, got {other:?}"),
            }
            assert_eq!(app.isolator, IsolatorMode::Standard);
            assert_eq!(list.pending().unwrap().len(), 1);

            let restored = list.restore(&mut app, true).unwrap();
            assert!(matches!(restored.as_slice(), [Restored::Done(_)]));
            assert_eq!(app.isolator, IsolatorMode::SoundSystem);
            assert!(list.pending().unwrap().is_empty());
        }
        // Restore leaves an entry alone when it is already as before.
        {
            let temp = TempDir::new("already");
            let store = Store::open(temp.path()).unwrap();
            let list = undo(&store);
            list.record(UndoEntry::IsolatorMode {
                before: IsolatorMode::SoundSystem,
                after: IsolatorMode::Club,
            })
            .unwrap();
            let mut app = FakeApp::new();
            app.isolator = IsolatorMode::SoundSystem;
            let restored = list.restore(&mut app, false).unwrap();
            assert!(matches!(restored.as_slice(), [Restored::Done(_)]));
            assert_eq!(app.isolator, IsolatorMode::SoundSystem);
            assert!(list.pending().unwrap().is_empty());
        }
        // Buffer restore reports a changed output device.
        {
            let temp = TempDir::new("device");
            let store = Store::open(temp.path()).unwrap();
            let list = undo(&store);
            list.record(UndoEntry::Buffer {
                before: 256,
                after: 64,
                device: Some("Studio Interface".into()),
            })
            .unwrap();
            let mut app = FakeApp::new();
            app.output = Some("Other Interface".into());
            app.buffer = Some(64);
            let restored = list.restore(&mut app, false).unwrap();
            match restored.as_slice() {
                [Restored::ChangedSince { now, .. }] => {
                    assert!(now.contains("Other Interface"), "{now}");
                    assert!(now.contains("64"), "{now}");
                }
                other => panic!("expected ChangedSince, got {other:?}"),
            }
            assert_eq!(app.buffer, Some(64));
            assert_eq!(list.pending().unwrap().len(), 1);

            // With overwrite the buffer goes back on the current output and never sends force.
            let restored = list.restore(&mut app, true).unwrap();
            assert!(matches!(restored.as_slice(), [Restored::Done(_)]));
            assert_eq!(app.buffer, Some(256));
            let params = app.last_audio.as_ref().unwrap();
            assert_eq!(params.force, None);
            assert!(list.pending().unwrap().is_empty());
        }
        // Restore with slktr closed keeps the entry.
        {
            let temp = TempDir::new("closed");
            let store = Store::open(temp.path()).unwrap();
            let list = undo(&store);
            let entry = UndoEntry::IsolatorMode {
                before: IsolatorMode::SoundSystem,
                after: IsolatorMode::Club,
            };
            list.record(entry.clone()).unwrap();
            let mut app = FakeApp::new();
            app.running = false;
            let error = list.restore(&mut app, false).unwrap_err();
            assert_eq!(error, AppError::NotRunning);
            assert_eq!(list.pending().unwrap(), vec![entry]);
        }
        // A refused change stays on the list with the plain reason.
        {
            let temp = TempDir::new("refused");
            let store = Store::open(temp.path()).unwrap();
            let list = undo(&store);
            list.record(UndoEntry::Buffer {
                before: 256,
                after: 64,
                device: Some("Studio Interface".into()),
            })
            .unwrap();
            let mut app = FakeApp::new();
            app.buffer = Some(64);
            app.refuse_audio = Some("Pause the deck before changing the buffer.".into());
            let restored = list.restore(&mut app, false).unwrap();
            match restored.as_slice() {
                [Restored::Failed { reason, .. }] => {
                    assert_eq!(reason, "Pause the deck before changing the buffer.")
                }
                other => panic!("expected Failed, got {other:?}"),
            }
            assert_eq!(app.buffer, Some(64));
            assert_eq!(list.pending().unwrap().len(), 1);
        }
        // Forget empties the list.
        {
            let temp = TempDir::new("forget");
            let store = Store::open(temp.path()).unwrap();
            let list = undo(&store);
            list.record(UndoEntry::Pickup {
                before: false,
                after: true,
            })
            .unwrap();
            list.forget().unwrap();
            assert!(list.pending().unwrap().is_empty());
        }
    }
}

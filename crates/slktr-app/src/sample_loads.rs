//! Sampler loads: single pads, or a whole kit, never both.
//!
//! A pad's sound, name and path change together, on the UI thread, when a load lands. Until then,
//! and if it fails, the job alone knows about the new file.

use super::*;
use crate::audio::track::{PlaybackDecodeGuard, Track};
use crate::sample_kit::{LoadedKit, PendingKit};
use slktr_core::i18n::Text;
use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
use std::thread::JoinHandle;

pub(crate) struct PadLoad {
    slot: usize,
    path: PathBuf,
    worker: JoinHandle<Result<Track, String>>,
}

/// The only record of what the sampler is loading.
pub(crate) enum SampleLoads {
    /// The pads being loaded, independently of each other. Empty is idle.
    Pads(Vec<PadLoad>),
    /// Replaces every pad, so nothing else may load meanwhile.
    Kit(PendingKit),
}

impl Default for SampleLoads {
    fn default() -> Self {
        Self::Pads(Vec::new())
    }
}

impl SampleLoads {
    pub(crate) fn is_busy(&self) -> bool {
        match self {
            Self::Pads(pads) => !pads.is_empty(),
            Self::Kit(_) => true,
        }
    }

    pub(crate) fn kit_is_loading(&self) -> bool {
        matches!(self, Self::Kit(_))
    }

    pub(crate) fn pad_is_loading(&self, slot: usize) -> bool {
        matches!(self, Self::Pads(pads) if pads.iter().any(|load| load.slot == slot))
    }

    fn take_finished_pad(&mut self) -> Option<PadLoad> {
        let Self::Pads(pads) = self else {
            return None;
        };
        let index = pads.iter().position(|load| load.worker.is_finished())?;
        Some(pads.remove(index))
    }

    fn take_finished_kit(&mut self) -> Option<Result<LoadedKit, String>> {
        if !matches!(self, Self::Kit(kit) if kit.worker.is_finished()) {
            return None;
        }
        match std::mem::take(self) {
            Self::Kit(kit) => Some(join(kit.worker)),
            Self::Pads(_) => None,
        }
    }
}

fn join<T>(worker: JoinHandle<Result<T, String>>) -> Result<T, String> {
    worker
        .join()
        .unwrap_or_else(|_| Err("the loader stopped unexpectedly".into()))
}

impl State {
    /// The one check before anything replaces the whole kit. Says why when it refuses.
    pub(crate) fn refuse_while_sampler_loads(&mut self) -> bool {
        let busy = self.sample_loads.is_busy();
        if busy {
            self.status = TextKey::MessageWaitForSampleLoadingToFinish.into();
        }
        busy
    }

    /// The same for changing one pad: other pads may still be loading.
    fn refuse_while_pad_loads(&mut self, slot: usize) -> bool {
        let busy = self.sample_loads.kit_is_loading() || self.sample_loads.pad_is_loading(slot);
        if busy {
            self.status = TextKey::MessageWaitForSampleLoadingToFinish.into();
        }
        busy
    }

    /// Starts a kit load. `load` runs only if the sampler is free.
    pub(crate) fn start_kit_load(
        &mut self,
        load: impl FnOnce() -> Result<PendingKit, String>,
        status: Text,
    ) {
        if self.refuse_while_sampler_loads() {
            return;
        }
        self.status = match load() {
            Ok(kit) => {
                self.sample_loads = SampleLoads::Kit(kit);
                status
            }
            Err(error) => say::MessageCouldNotLoadSamplePreset {
                error: reason(&error),
            }
            .say(),
        };
    }

    pub fn load_sample_async(&mut self, slot: usize, path: PathBuf) {
        let slot = slot.min(PAD_COUNT - 1);
        if self.refuse_while_pad_loads(slot) {
            return;
        }
        let SampleLoads::Pads(pads) = &mut self.sample_loads else {
            return;
        };
        let file = path.clone();
        let engine_rate = self.engine.sample_rate();
        let worker = std::thread::Builder::new()
            .name("pad-decode".into())
            .spawn(move || {
                let _decode_guard = PlaybackDecodeGuard::enter();
                Track::decode_file_at(file, engine_rate, || false).map(|decoded| decoded.track)
            });
        self.status = match worker {
            Ok(worker) => {
                pads.push(PadLoad { slot, path, worker });
                say::MessageLoadingSample {
                    slot: format!("{:02}", slot + 1),
                }
                .say()
            }
            Err(error) => say::MessageCouldNotLoadSample {
                error: reason(&error),
            }
            .say(),
        };
    }

    pub fn clear_sample(&mut self, slot: usize) {
        let slot = slot.min(PAD_COUNT - 1);
        if self.refuse_while_pad_loads(slot) {
            return;
        }
        self.status = match self.put_sample(slot, None) {
            Ok(()) => say::MessageSampleCleared {
                slot: format!("{:02}", slot + 1),
            }
            .say(),
            Err(error) => say::MessageCouldNotClearSample {
                error: reason(&error),
            }
            .say(),
        };
    }

    /// Changes one pad's sound, name and path together, or nothing on error.
    fn put_sample(&mut self, slot: usize, sample: Option<(Track, PathBuf)>) -> Result<(), String> {
        let (track, path) = sample.unzip();
        let name = track.as_ref().map_or("", |track| track.name()).to_owned();
        self.engine.replace_sample(slot, track)?;
        self.sample_names[slot] = name;
        self.sample_paths[slot] = path;
        self.sample_kit = None;
        Ok(())
    }

    /// Changes every pad's sound, name and path together, or nothing on error.
    pub(crate) fn put_sample_bank(
        &mut self,
        bank: audio::sampler::SampleBank,
        paths: [Option<PathBuf>; PAD_COUNT],
    ) -> Result<(), String> {
        self.engine.install_sample_bank(bank)?;
        self.sample_names = self.engine.sample_names();
        self.sample_paths = paths;
        self.selected_pad = 0;
        Ok(())
    }

    pub(crate) fn put_empty_sample_bank(&mut self) -> Result<(), String> {
        self.put_sample_bank(
            audio::sampler::SampleBank::empty(),
            std::array::from_fn(|_| None),
        )
    }

    /// Lands finished loads. Returns true when any ended.
    pub(crate) fn poll_sample_loads(&mut self) -> bool {
        let mut changed = false;
        if let Some(loaded) = self.sample_loads.take_finished_kit() {
            self.status = match loaded.and_then(|kit| self.land_kit(kit)) {
                Ok(name) => say::MessageLoadedPads {
                    name: &name,
                    pads: &PAD_COUNT,
                }
                .say(),
                Err(error) => say::MessageCouldNotLoadSamplePreset {
                    error: reason(&error),
                }
                .say(),
            };
            changed = true;
        }
        let mut messages = Vec::new();
        while let Some(PadLoad { slot, path, worker }) = self.sample_loads.take_finished_pad() {
            let landed = join(worker).and_then(|track| self.put_sample(slot, Some((track, path))));
            messages.push(match landed {
                Ok(()) => say::SampleLoadsSampleLoaded {
                    slot: format!("{:02}", slot + 1),
                    name: &self.sample_names[slot],
                }
                .say(),
                Err(error) => say::SampleLoadsSampleNotLoaded {
                    slot: format!("{:02}", slot + 1),
                    error: reason(&error),
                }
                .say(),
            });
        }
        if !messages.is_empty() {
            self.status = Text::join(&messages, "; ");
            changed = true;
        }
        changed
    }

    fn land_kit(&mut self, kit: LoadedKit) -> Result<String, String> {
        self.put_sample_bank(kit.bank, kit.paths)?;
        self.sample_kit = kit.bundled_index;
        self.custom_sample_kit_name = kit.bundled_index.is_none().then(|| kit.name.clone());
        if let Some(entries) = kit.pad_params {
            self.reset_pad_params_to_defaults();
            for entry in entries.into_iter().filter(|entry| entry.slot < PAD_COUNT) {
                let slot = entry.slot;
                let params = &self.params;
                params.set(ParamId::SAMPLE_GAIN[slot], entry.gain);
                params.set(ParamId::SAMPLE_START[slot], entry.start);
                params.set(ParamId::SAMPLE_ECHO_SEND[slot], entry.echo_send);
                params.set(ParamId::SAMPLE_REVERB_SEND[slot], entry.reverb_send);
                params.set_bool(ParamId::SAMPLE_PLAY_MODE[slot], entry.loop_mode);
            }
        }
        Ok(kit.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck_load_tests::TempDir;

    fn settle(state: &mut State) {
        let started = Instant::now();
        while state.sample_loads.is_busy() {
            assert!(started.elapsed() < Duration::from_secs(30), "load hangs");
            state.poll_sample_loads();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn pad_loads_keep_the_chosen_path_and_kit_changes_wait() {
        // P10 failed pad load keeps new path.
        {
            let dir = TempDir::new("p10");
            let (good, bad) = (dir.wav("good.wav", 1), dir.broken("bad.wav"));
            let mut state = State::new();
            state.load_sample_async(0, good.clone());
            assert_eq!(state.sample_paths[0], None, "not before it lands");
            settle(&mut state);
            assert_eq!(state.sample_names[0], "good");
            assert_eq!(state.sample_paths[0].as_ref(), Some(&good));

            state.load_sample_async(0, bad);
            settle(&mut state);
            assert!(
                state.status.en().contains("Could not load"),
                "{}",
                state.status.en()
            );
            assert_eq!(state.sample_names[0], "good");
            assert_eq!(state.sample_paths[0].as_ref(), Some(&good));
            assert!((state.sample_duration(0) - 1.0).abs() < 0.01);
            let saved = state.snapshot_sample_kit("kit".into());
            assert_eq!(saved.pads[0].path, Some(good));
        }

        // Every kit change waits for loading pads.
        {
            let dir = TempDir::new("busy");
            let (pad, blank) = (dir.wav("pad.wav", 20), dir.0.join("blank.json"));
            let mut state = State::new();
            state.load_sample_async(3, pad.clone());
            let changes: [&dyn Fn(&mut State); 5] = [
                &|state| state.create_new_sample_kit_at(&blank),
                &|state| state.load_sample_kit_from(blank.clone()),
                &|state| state.reset_sample_kit(),
                &|state| {
                    state.select_dropdown(DropdownAction::SelectSampleKit(0), &mut Tx::default());
                },
                &|state| state.clear_sample(3),
            ];
            for change in changes {
                state.status.clear();
                change(&mut state);
                assert_eq!(state.status.en(), "Wait for sample loading to finish.");
                assert!(state.sample_loads.pad_is_loading(3));
            }
            assert!(!blank.exists());
            settle(&mut state);
            assert_eq!(state.sample_paths[3], Some(pad));
        }
    }
}

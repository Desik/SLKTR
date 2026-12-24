//! Deck load regressions: refusals, failures and Global Stop must never cost a deck its track.

use super::*;

/// Declare before the `State` that uses it so it is removed afterwards.
pub(crate) struct TempDir(pub PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("slktr-deck-load-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// Silent: the tests open the real output device when there is one.
    pub(crate) fn wav(&self, name: &str, seconds: u32) -> PathBuf {
        let path = self.0.join(name);
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..44_100 * seconds * 2 {
            writer.write_sample(0_i16).unwrap();
        }
        writer.finalize().unwrap();
        path
    }

    pub(crate) fn broken(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, b"not audio").unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dual_deck_state() -> State {
    let mut state = State::new();
    // Fields rather than `set_layout`, which writes the settings file.
    state.settings.layout = LayoutMode::DualDeck;
    state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
    state
}

impl State {
    /// For tests that wait on the engine alone: no load may have failed.
    pub(crate) fn adopt_successful_loads(&mut self) {
        for deck in 0..2 {
            assert_eq!(self.engine.take_deck_load_error(deck), None);
        }
        self.adopt_deck_loads();
    }
}

/// Polls like the UI until both decks have adopted the outcome of their loads.
fn settle(state: &mut State) {
    let started = Instant::now();
    while state.deck_loading(0) || state.deck_loading(1) {
        assert!(started.elapsed() < Duration::from_secs(60), "load hangs");
        std::thread::sleep(Duration::from_millis(5));
        state.poll(started.elapsed().as_secs_f64(), &mut Tx::default());
    }
}

#[test]
fn p02_second_load_while_loading() {
    let dir = TempDir::new("p02");
    let (first, second) = (dir.wav("first.wav", 120), dir.wav("second.wav", 1));
    let mut state = dual_deck_state();
    state.load_track_with_policy(0, first.clone(), false, true);
    state.load_track_with_policy(0, second, false, true);
    assert!(state.status.contains("already loading"), "{}", state.status);
    settle(&mut state);
    assert!(state.deck_track_paths[0].is_some());
    assert_eq!(state.deck_track_paths[0], Some(first));
    assert_eq!(state.deck_names[0], "first");
    assert!((state.deck_durations[0] - 120.0).abs() < 0.1);
}

#[test]
fn p03_failed_load_over_a_loaded_deck() {
    let dir = TempDir::new("p03");
    let (good, bad) = (dir.wav("good.wav", 2), dir.broken("bad.wav"));
    let mut state = dual_deck_state();
    state.load_track_with_policy(0, good.clone(), false, true);
    settle(&mut state);
    let mut analysis = TrackAnalysis::new(FileFingerprint::from_path(&good).unwrap());
    analysis.set_bpm(140.0, 1.0);
    state
        .analysis_cache
        .insert(good.clone(), analysis.fingerprint, analysis);

    state.load_track_with_policy(0, bad, false, true);
    assert_eq!(state.deck_track_paths[0].as_ref(), Some(&good));
    settle(&mut state);
    assert!(state.status.contains("Could not load"), "{}", state.status);
    assert_eq!(state.deck_names[0], "good");
    assert!(state.deck_track_paths[0].is_some());
    assert_eq!(state.deck_track_paths[0], Some(good));
    assert!((state.engine.duration_deck_seconds(0) - 2.0).abs() < 0.1);
    assert!(state.deck_analysis(0).is_some());
}

#[test]
fn p04_global_stop_during_load() {
    let dir = TempDir::new("p04");
    let long = dir.wav("long.wav", 120);
    let mut state = dual_deck_state();
    state.load_track_with_policy(0, long.clone(), true, true);
    assert!(state.engine.deck_loading(0));
    state.global_stop();
    settle(&mut state);
    assert_eq!(state.deck_track_paths[0], Some(long));
    assert!(!state.engine.is_playing_deck(0));
}

#[test]
fn p11_next_while_target_deck_is_loading() {
    let dir = TempDir::new("p11");
    let source = dir.wav("source.wav", 2);
    let users = dir.wav("users.wav", 120);
    let queued = dir.wav("queued.wav", 1);
    let mut state = dual_deck_state();
    state.load_track_with_policy(0, source, false, true);
    settle(&mut state);
    state.library.prepare = vec![queued];
    state.load_track_with_policy(1, users.clone(), false, true);
    state.trigger_autodj_next();
    assert!(state.status.contains("already loading"), "{}", state.status);
    settle(&mut state);
    assert!(state.deck_track_paths[1].is_some());
    assert_eq!(state.deck_track_paths[1], Some(users));
    assert_eq!(state.deck_names[1], "users");
    assert_eq!(state.library.prepare.len(), 1);
}

#[test]
fn pausing_during_an_autoplay_load_cancels_its_autoplay() {
    let dir = TempDir::new("pause");
    let (short, long) = (dir.wav("short.wav", 30), dir.wav("long.wav", 120));
    let mut state = dual_deck_state();
    state.load_track_with_policy(0, short, true, false);
    settle(&mut state);
    assert!(state.engine.is_playing_deck(0));
    state.load_track_with_policy(0, long.clone(), true, false);
    assert!(state.engine.deck_loading(0));
    state.toggle_play(0);
    settle(&mut state);
    assert_eq!(state.deck_track_paths[0], Some(long));
    assert!(!state.engine.is_playing_deck(0));
}

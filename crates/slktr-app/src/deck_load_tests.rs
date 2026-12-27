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
        self.constant(name, seconds, 0)
    }

    /// Not silent, so AutoDJ does not trim it away. The constant level is inaudible.
    pub(crate) fn tone(&self, name: &str, seconds: u32) -> PathBuf {
        self.constant(name, seconds, 1_200)
    }

    fn constant(&self, name: &str, seconds: u32, level: i16) -> PathBuf {
        const RATE: u32 = 44_100;
        const FRAME_BYTES: u16 = 4;
        let path = self.0.join(name);
        // Written whole: a sample at a time takes seconds for the long files in a debug build.
        let samples = (RATE * seconds * 2) as usize;
        let data = level.to_le_bytes().repeat(samples);
        let length = data.len() as u32;
        let mut wav = Vec::with_capacity(44 + data.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + length).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2_u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&RATE.to_le_bytes());
        wav.extend_from_slice(&(RATE * u32::from(FRAME_BYTES)).to_le_bytes());
        wav.extend_from_slice(&FRAME_BYTES.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&length.to_le_bytes());
        wav.extend_from_slice(&data);
        std::fs::write(&path, wav).unwrap();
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

    pub(crate) fn wait_for_deck_loads(&mut self) {
        let started = Instant::now();
        while self.engine.deck_loading(0) || self.engine.deck_loading(1) {
            assert!(started.elapsed() < Duration::from_secs(10), "load hangs");
            std::thread::sleep(Duration::from_millis(5));
        }
        self.adopt_successful_loads();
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

/// p02, p04: a second load, Global Stop and PAUSE while a long track is still loading.
#[test]
fn a_slow_load_survives_a_second_load_and_global_stop_and_pause_cancel_its_autoplay() {
    let dir = TempDir::new("slow");
    // Short still has to outlast the checks on a slow machine.
    let (long, short) = (dir.wav("long.wav", 60), dir.wav("short.wav", 30));
    let mut state = dual_deck_state();
    state.load_track_with_policy(0, long.clone(), false, true);
    state.load_track_with_policy(0, short.clone(), false, true);
    assert!(state.status.contains("already loading"), "{}", state.status);
    settle(&mut state);
    assert_eq!(state.deck_track_paths[0].as_ref(), Some(&long));
    assert_eq!(state.deck_names[0], "long");
    assert!((state.deck_durations[0] - 60.0).abs() < 0.1);

    let interrupts: [fn(&mut State); 2] = [State::global_stop, |state| state.toggle_play(0)];
    for interrupt in interrupts {
        state.load_track_with_policy(0, short.clone(), true, false);
        settle(&mut state);
        assert_eq!(state.deck_track_paths[0].as_ref(), Some(&short));
        assert!(state.engine.is_playing_deck(0));
        state.load_track_with_policy(0, long.clone(), true, false);
        assert!(state.engine.deck_loading(0));
        interrupt(&mut state);
        settle(&mut state);
        assert_eq!(state.deck_track_paths[0].as_ref(), Some(&long));
        assert!(!state.engine.is_playing_deck(0));
    }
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
fn p11_next_while_target_deck_is_loading() {
    let dir = TempDir::new("p11");
    let source = dir.wav("source.wav", 2);
    let users = dir.wav("users.wav", 60);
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
fn next_prev_track_nonblocking_and_stale_gen_rejected() {
    let dir = TempDir::new("next-prev-gen");
    let t1 = dir.wav("track1.wav", 4);
    let t2 = dir.wav("track2.wav", 4);
    let t3 = dir.wav("track3.wav", 4);
    let mut state = dual_deck_state();
    state.add_crate_files_for(0, vec![t1.clone(), t2.clone(), t3.clone()]);
    state.load_crate_index_for(0, 0);
    settle(&mut state);
    assert_eq!(state.deck_track_paths[0].as_ref(), Some(&t1));

    // Request next and immediately supersede with another next, then prev — each UI call must
    // return well under one 16 ms frame budget (< 5 ms) and increment load_gen monotonically.
    let t_next1 = Instant::now();
    let gen_1 = state.request_next_track(0).expect("next 1 accepted");
    let next1_ms = t_next1.elapsed().as_secs_f64() * 1000.0;
    assert!(
        next1_ms < 5.0,
        "request_next_track() took {next1_ms:.2} ms (budget < 5 ms)"
    );

    let t_next2 = Instant::now();
    let gen_2 = state.request_next_track(0).expect("next 2 accepted");
    let next2_ms = t_next2.elapsed().as_secs_f64() * 1000.0;
    assert!(
        next2_ms < 5.0,
        "second request_next_track() took {next2_ms:.2} ms (budget < 5 ms)"
    );
    assert!(gen_2 > gen_1, "load_gen must increment: {gen_1} -> {gen_2}");

    let t_prev = Instant::now();
    let gen_3 = state.request_prev_track(0).expect("prev accepted");
    let prev_ms = t_prev.elapsed().as_secs_f64() * 1000.0;
    assert!(
        prev_ms < 5.0,
        "request_prev_track() took {prev_ms:.2} ms (budget < 5 ms)"
    );
    assert!(gen_3 > gen_2, "load_gen must increment: {gen_2} -> {gen_3}");

    // Stepping 0 -> +1 (t2) -> +1 (t3) -> -1 (t2) must land on t2 cleanly.
    settle(&mut state);
    assert_eq!(state.deck_track_paths[0].as_ref(), Some(&t2));

    // Build real WaveformCaches from synthetic multi-minute stereo PCM buffers (3 min @ 44.1 kHz)
    // and verify a delayed gen_1 completion never overwrites an active/completed gen_2 cache.
    let pcm_len = 44_100 * 180 * 2;
    let synth_stale = vec![0.25_f32; pcm_len];
    let synth_fresh = vec![0.75_f32; pcm_len];
    let stale_cache = Arc::new(slktr_core::waveform::WaveformCache::from_stereo_pcm(
        &synth_stale,
        44_100,
    ));
    let fresh_cache = Arc::new(slktr_core::waveform::WaveformCache::from_stereo_pcm(
        &synth_fresh,
        44_100,
    ));
    // Drain any prior background waveform build and advance to a clean generation so we can
    // deterministically inject a delayed stale gen_1 after gen_2 is active.
    let _ = state.poll_deck_waveform_caches();
    let active_gen = state.deck_waveform_gen[0].wrapping_add(10);
    state.deck_waveform_gen[0] = active_gen;
    state.deck_waveform_cache[0] = Some(fresh_cache.clone());

    // Delayed gen_1 arrives after gen_2 is already active: must be discarded.
    state
        .waveform_cache_tx
        .send((0, active_gen - 1, stale_cache))
        .unwrap();
    assert!(!state.poll_deck_waveform_caches());
    assert!(Arc::ptr_eq(
        state.deck_waveform_cache[0].as_ref().unwrap(),
        &fresh_cache
    ));
}

#[test]
fn rapid_next_prev_skips_stay_within_ui_frame_budget() {
    let dir = TempDir::new("frame-budget");
    let tracks: Vec<PathBuf> = (0..5)
        .map(|i| dir.wav(&format!("riddim_{i}.wav"), 3))
        .collect();
    let mut state = dual_deck_state();
    state.add_crate_files_for(0, tracks.clone());
    state.load_crate_index_for(0, 0);
    settle(&mut state);

    let mut max_tick_ms = 0.0_f64;
    let mut tx = Tx::default();
    let mut now = 0.0_f64;
    for step in 0..8 {
        let tick_start = Instant::now();
        let req = if step % 3 == 2 {
            state.request_prev_track(0)
        } else {
            state.request_next_track(0)
        };
        assert!(
            req.is_some(),
            "skip {step} must be accepted without stalling"
        );
        now += 0.016;
        state.poll(now, &mut tx);
        let tick_ms = tick_start.elapsed().as_secs_f64() * 1000.0;
        if tick_ms > max_tick_ms {
            max_tick_ms = tick_ms;
        }
    }
    // Even in unoptimized debug builds, non-blocking request + poll must stay well under a
    // 16 ms frame budget (allow 25 ms headroom only for debug-mode CI jitter; release is < 1 ms).
    let budget_ms = if cfg!(debug_assertions) { 25.0 } else { 16.0 };
    assert!(
        max_tick_ms < budget_ms,
        "max UI tick during rapid Next/Prev skips was {max_tick_ms:.2} ms (budget < {budget_ms:.1} ms)"
    );
    settle(&mut state);
    assert!(state.deck_track_paths[0].is_some());
}

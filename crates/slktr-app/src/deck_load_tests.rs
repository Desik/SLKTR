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

#[test]
fn load_races_keep_the_newest_pick() {
    // p02, p04: a second pick, a remote load, Global Stop and PAUSE while a long track is still
    // loading.
    {
        let dir = TempDir::new("slow");
        // Short still has to outlast the checks on a slow machine.
        let (long, short) = (dir.wav("long.wav", 60), dir.wav("short.wav", 30));
        let mut state = dual_deck_state();
        state.load_track(0, short.clone());
        state.load_track(0, long.clone());
        // A remote load never takes the place of the DJ's pick.
        state.load_track_remote(0, short.clone());
        assert!(
            state.status.en().contains("already loading"),
            "{}",
            state.status.en()
        );
        settle(&mut state);
        assert_eq!(state.deck_track_paths[0].as_ref(), Some(&long));
        assert_eq!(state.deck_names[0], "long");
        assert!((state.deck_durations[0] - 60.0).abs() < 0.1);
        assert!(!state.engine.is_playing_deck(0));

        state.add_crate_files_for(0, vec![short.clone(), long.clone()]);
        let index = |state: &State, path: &PathBuf| {
            let entries = &state.crate_a.entries;
            entries.iter().position(|e| &e.path == path).unwrap()
        };
        let (short_at, long_at) = (index(&state, &short), index(&state, &long));
        let interrupts: [fn(&mut State); 2] = [State::global_stop, |state| state.toggle_play(0)];
        for interrupt in interrupts {
            state.load_crate_index_for(0, short_at);
            settle(&mut state);
            assert_eq!(state.deck_track_paths[0].as_ref(), Some(&short));
            assert!(state.engine.is_playing_deck(0));
            state.load_crate_index_for(0, long_at);
            assert!(state.engine.deck_loading(0));
            interrupt(&mut state);
            settle(&mut state);
            assert_eq!(state.deck_track_paths[0].as_ref(), Some(&long));
            assert!(!state.engine.is_playing_deck(0));
        }
    }

    // P03 failed load over a loaded deck.
    {
        let dir = TempDir::new("p03");
        let (good, bad) = (dir.wav("good.wav", 2), dir.broken("bad.wav"));
        let mut state = dual_deck_state();
        state.load_track(0, good.clone());
        settle(&mut state);
        let mut analysis = TrackAnalysis::new(FileFingerprint::from_path(&good).unwrap());
        analysis.set_bpm(140.0, 1.0);
        state
            .analysis_cache
            .insert(good.clone(), analysis.fingerprint, analysis);

        state.load_track(0, bad);
        assert_eq!(state.deck_track_paths[0].as_ref(), Some(&good));
        settle(&mut state);
        assert!(
            state.status.en().contains("Could not load"),
            "{}",
            state.status.en()
        );
        assert_eq!(state.deck_names[0], "good");
        assert!(state.deck_track_paths[0].is_some());
        assert_eq!(state.deck_track_paths[0], Some(good));
        assert!((state.engine.duration_deck_seconds(0) - 2.0).abs() < 0.1);
        assert!(state.deck_analysis(0).is_some());
    }

    // P11 next while target deck is loading.
    {
        let dir = TempDir::new("p11");
        let source = dir.wav("source.wav", 2);
        let users = dir.wav("users.wav", 60);
        let queued = dir.wav("queued.wav", 1);
        let mut state = dual_deck_state();
        state.load_track(0, source);
        settle(&mut state);
        state.library.prepare = vec![queued];
        state.load_track(1, users.clone());
        state.trigger_autodj_next();
        assert!(
            state.status.en().contains("already loading"),
            "{}",
            state.status.en()
        );
        settle(&mut state);
        assert!(state.deck_track_paths[1].is_some());
        assert_eq!(state.deck_track_paths[1], Some(users));
        assert_eq!(state.deck_names[1], "users");
        assert_eq!(state.library.prepare.len(), 1);
    }
}

/// The time a UI call may take here. Shared cloud machines (`CI` is set) stop for several
/// milliseconds at random, so they get ten times more, which still catches the one to two second
/// stall that these tests guard against.
fn ui_budget_ms(local: f64) -> f64 {
    if std::env::var_os("CI").is_some() {
        local * 10.0
    } else {
        local
    }
}

#[test]
fn skips_select_and_reject_stale_loads() {
    // Next prev track nonblocking and stale gen rejected.
    {
        let budget_ms = ui_budget_ms(5.0);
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
            next1_ms < budget_ms,
            "request_next_track() took {next1_ms:.2} ms (budget < {budget_ms} ms)"
        );

        let t_next2 = Instant::now();
        let gen_2 = state.request_next_track(0).expect("next 2 accepted");
        let next2_ms = t_next2.elapsed().as_secs_f64() * 1000.0;
        assert!(
            next2_ms < budget_ms,
            "second request_next_track() took {next2_ms:.2} ms (budget < {budget_ms} ms)"
        );
        assert!(gen_2 > gen_1, "load_gen must increment: {gen_1} -> {gen_2}");

        let t_prev = Instant::now();
        let gen_3 = state.request_prev_track(0).expect("prev accepted");
        let prev_ms = t_prev.elapsed().as_secs_f64() * 1000.0;
        assert!(
            prev_ms < budget_ms,
            "request_prev_track() took {prev_ms:.2} ms (budget < {budget_ms} ms)"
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

    // A skip selects the new track in tree and query modes.
    {
        let dir = TempDir::new("skip-bpm-target");
        let sub = dir.0.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let t0 = dir.wav("a_first.wav", 2);
        let t1 = {
            let path = sub.join("b_nested.wav");
            std::fs::copy(&t0, &path).unwrap();
            path
        };
        let t2 = dir.wav("c_third.wav", 2);

        let mut state = dual_deck_state();
        state.crate_a.folders.push(dir.0.clone());
        state.add_crate_files_for(0, vec![t0.clone(), t1.clone(), t2.clone()]);
        // Collapse the subfolder so we also verify ancestor expansion on skip.
        state.crate_a.expanded.clear();
        state.load_crate_index_for(0, 0);
        settle(&mut state);
        assert_eq!(state.deck_track_paths[0].as_ref(), Some(&t0));

        // Tree mode: skip from t0 -> t1, inside collapsed `sub`.
        let _ = state.request_next_track(0).expect("next in tree mode");
        settle(&mut state);
        assert_eq!(state.deck_track_paths[0].as_ref(), Some(&t1));
        assert!(
            state.crate_a.expanded.contains(&sub),
            "ancestor folder `sub` must expand when skipping into it"
        );
        let selected = |state: &State| state.crate_a.entries[state.crate_a.selected].path.clone();
        assert_eq!(selected(&state), t1);

        // Active query mode: filter to `c_third`, skip onto t2.
        state.crate_a.query.text = "c_third".to_owned();
        let _ = state.request_next_track(0).expect("next in query mode");
        settle(&mut state);
        assert_eq!(state.deck_track_paths[0].as_ref(), Some(&t2));
        assert_eq!(selected(&state), t2);
    }

    // With the library sorted by TIME, a loaded track whose length is new moves in place. It used to
    // filter and sort the whole library on the UI thread, which paused the window.
    {
        use crate::track_meta::{LibrarySortColumn, SortDirection};
        let dir = TempDir::new("time-sort");
        let mut state = dual_deck_state();
        let paths = [3, 1, 2].map(|seconds| dir.wav(&format!("{seconds}.wav"), seconds));
        state.add_crate_files_for(0, paths.to_vec());
        for entry in &mut state.library.entries {
            entry.duration = None;
        }
        state.library.invalidate_indexes();
        state.library_sort_column = LibrarySortColumn::Time;
        state.library_sort_direction = SortDirection::Asc;
        state.rebuild_library_cache();
        for path in &paths {
            state.load_track(0, path.clone());
            state.wait_for_deck_loads();
            assert_eq!(state.deck_track_paths[0].as_ref(), Some(path));
            assert!(!state.library_search_pending, "a full rebuild was queued");
            let moved = state.library_view_cache.rows.clone();
            state.library.invalidate_indexes();
            state.rebuild_library_cache();
            assert_eq!(moved, state.library_view_cache.rows);
        }
        let order: Vec<_> = (0..3).map(|row| state.library_path(row).unwrap()).collect();
        assert_eq!(order, [&paths[1], &paths[2], &paths[0]].map(PathBuf::clone));
    }
}

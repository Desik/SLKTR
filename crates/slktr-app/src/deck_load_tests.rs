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

/// With the library sorted by TIME, a loaded track whose length is new moves in place. It used to
/// filter and sort the whole library on the UI thread, which paused the window.
#[test]
fn a_new_track_length_moves_one_row_instead_of_sorting_the_library_again() {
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
        state.load_track_with_policy(0, path.clone(), false, true);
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

#[test]
fn next_prev_track_nonblocking_and_stale_gen_rejected() {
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
    let budget_ms = ui_budget_ms(if cfg!(debug_assertions) { 25.0 } else { 16.0 });
    assert!(
        max_tick_ms < budget_ms,
        "max UI tick during rapid Next/Prev skips was {max_tick_ms:.2} ms (budget < {budget_ms:.1} ms)"
    );
    settle(&mut state);
    assert!(state.deck_track_paths[0].is_some());
}

#[test]
fn skip_then_cycle_bpm_multiplier_targets_newly_selected_track_in_tree_and_query_modes() {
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

    // Tree mode: skip from t0 -> t1 (inside collapsed `sub`), then cycle BPM multiplier.
    let _ = state.request_next_track(0).expect("next in tree mode");
    settle(&mut state);
    assert_eq!(state.deck_track_paths[0].as_ref(), Some(&t1));
    assert!(
        state.crate_a.expanded.contains(&sub),
        "ancestor folder `sub` must expand when skipping into it"
    );
    state.cycle_selected_bpm_multiplier(0);
    assert_eq!(
        state.analysis_cache.get(&t1).map(|a| a.bpm_multiplier),
        Some(BpmMultiplier::Double),
        "tree mode: newly skipped track t1 must receive the BPM multiplier change"
    );
    assert_ne!(
        state.analysis_cache.get(&t0).map(|a| a.bpm_multiplier),
        Some(BpmMultiplier::Double),
        "tree mode: previous track t0 must not be modified"
    );

    // Active query mode: filter to `c_third`, skip onto t2, then cycle BPM multiplier.
    state.crate_a.query.text = "c_third".to_owned();
    let _ = state.request_next_track(0).expect("next in query mode");
    settle(&mut state);
    assert_eq!(state.deck_track_paths[0].as_ref(), Some(&t2));
    state.cycle_selected_bpm_multiplier(0);
    assert_eq!(
        state.analysis_cache.get(&t2).map(|a| a.bpm_multiplier),
        Some(BpmMultiplier::Double),
        "query mode: newly skipped track t2 must receive the BPM multiplier change"
    );
}

#[test]
#[ignore = "reads a temporary copy of %APPDATA%\\SLKTR\\library.db for 15k-track timing proof"]
fn bench_15k_library_next_prev_before_vs_after() {
    let appdata = std::env::var_os("APPDATA").expect("APPDATA must be set");
    let src_db = PathBuf::from(appdata).join("SLKTR").join("library.db");
    assert!(src_db.is_file(), "missing {}", src_db.display());

    let dir = TempDir::new("bench-15k");
    let copy_db = dir.0.join("library.db");
    std::fs::copy(&src_db, &copy_db).expect("copy library.db");
    let wav_a = dir.wav("bench_a.wav", 2);
    let wav_b = dir.wav("bench_b.wav", 2);
    let wav_c = dir.wav("bench_c.wav", 2);

    let (db, snapshot) = crate::library_io::open_library(Some(copy_db.clone())).unwrap();
    let track_count = snapshot.library.entries.len();
    let deck_a_count = snapshot.decks[0].entries.len();
    eprintln!("BENCH_15K: loaded tracks={track_count}, deck_a_entries={deck_a_count}");

    let mut state = dual_deck_state();
    let store = Arc::new(std::sync::Mutex::new(crate::library_io::LibraryStore::new(
        db,
        snapshot.clone(),
    )));
    state.attach_test_library_store(store);
    state.library = snapshot.library;
    state.crate_a = snapshot.decks[0].clone();
    state.crate_b = snapshot.decks[1].clone();
    state.analysis_cache = snapshot.analysis;
    state.rebuild_library_cache();

    // Point 3 entries to our real temp WAVs: idx 0 has stored duration (2.0 s), idx 1 & 2 have
    // missing/changed duration (None / 99.0 s) so we measure both paths accurately.
    state.crate_a.entries[0].path = wav_a.clone();
    state.crate_a.entries[0].duration = Some(2.0);
    state.crate_a.entries[1].path = wav_b.clone();
    state.crate_a.entries[1].duration = None;
    state.crate_a.entries[2].path = wav_c.clone();
    state.crate_a.entries[2].duration = Some(99.0);
    state.library.entries[0].path = wav_a.clone();
    state.library.entries[0].duration = Some(2.0);
    state.library.entries[1].path = wav_b.clone();
    state.library.entries[1].duration = None;
    state.library.entries[2].path = wav_c.clone();
    state.library.entries[2].duration = Some(99.0);
    state.library.invalidate_indexes();
    state.crate_a.warm_path_index();
    state.crate_b.warm_path_index();

    // ── BEFORE (pre-fix UI-thread operations measured on the exact same 15k-track State) ──
    let reference = state.crate_reference_for(0);
    let t = Instant::now();
    let _ = state
        .crate_a
        .reveal_entry_with(1, &state.analysis_cache, reference);
    let before_reveal_ms = t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    state.sync_crate_query_selection(0);
    let before_sync_query_ms = t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let old_key = path_cache_key(&wav_b);
    let mut dummy = 0usize;
    for entry in &state.crate_a.entries {
        if path_cache_key(&entry.path) == old_key {
            dummy += 1;
        }
    }
    let before_linear_set_duration_ms = t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let _snap = state.library_snapshot();
    let before_snapshot_ms = t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    state.rebuild_library_cache();
    let before_rebuild_cache_ms = t.elapsed().as_secs_f64() * 1000.0;

    eprintln!(
        "BENCH_BEFORE (ms): reveal_entry_with={before_reveal_ms:.2}, sync_crate_query_selection={before_sync_query_ms:.2}, linear_set_duration={before_linear_set_duration_ms:.2}, library_snapshot={before_snapshot_ms:.2}, rebuild_library_cache={before_rebuild_cache_ms:.2}, dummy={dummy}"
    );

    // ── AFTER (real Next/Prev + adopt + poll + delayed save window on the same 15k State) ──
    state.crate_a.loaded = Some(0);
    let mut tx = Tx::default();
    let mut now = 0.0_f64;

    // 1. Rapid skips (8 skips across stored + missing/changed durations)
    let mut max_rapid_req_ms = 0.0_f64;
    let mut max_rapid_poll_ms = 0.0_f64;
    for step in 0..8 {
        let t = Instant::now();
        let _ = if step % 3 == 2 {
            state.request_prev_track(0)
        } else {
            state.request_next_track(0)
        };
        max_rapid_req_ms = max_rapid_req_ms.max(t.elapsed().as_secs_f64() * 1000.0);
        now += 0.035;
        let t = Instant::now();
        state.poll(now, &mut tx);
        max_rapid_poll_ms = max_rapid_poll_ms.max(t.elapsed().as_secs_f64() * 1000.0);
    }

    // 2. Skip onto stored-duration track (idx 0) and settle + wait past 250 ms save delay
    state.crate_a.loaded = Some(1);
    let t = Instant::now();
    let _ = state.request_prev_track(0);
    let after_stored_req_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut max_stored_poll_ms = 0.0_f64;
    let deadline = Instant::now() + Duration::from_secs(2);
    while state.engine.deck_loading(0) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(30));
        now += 0.035;
        let t = Instant::now();
        state.poll(now, &mut tx);
        max_stored_poll_ms = max_stored_poll_ms.max(t.elapsed().as_secs_f64() * 1000.0);
    }

    // 3. Skip onto missing-duration track (idx 1) and settle + wait past 250 ms save delay
    let t = Instant::now();
    let _ = state.request_next_track(0);
    let after_missing_req_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut max_missing_poll_ms = 0.0_f64;
    let deadline = Instant::now() + Duration::from_secs(2);
    while state.engine.deck_loading(0) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(30));
        now += 0.035;
        let t = Instant::now();
        state.poll(now, &mut tx);
        max_missing_poll_ms = max_missing_poll_ms.max(t.elapsed().as_secs_f64() * 1000.0);
    }

    // 4. Skip onto changed-duration track (idx 2, 99.0 s -> 2.0 s) and settle + delayed save window
    let t = Instant::now();
    let _ = state.request_next_track(0);
    let after_changed_req_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut max_changed_poll_ms = 0.0_f64;
    let deadline = Instant::now() + Duration::from_secs(2);
    while state.engine.deck_loading(0) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(30));
        now += 0.035;
        let t = Instant::now();
        state.poll(now, &mut tx);
        max_changed_poll_ms = max_changed_poll_ms.max(t.elapsed().as_secs_f64() * 1000.0);
    }

    eprintln!(
        "BENCH_AFTER (ms): rapid_req_max={max_rapid_req_ms:.2}, rapid_poll_max={max_rapid_poll_ms:.2}, stored_req={after_stored_req_ms:.2}, stored_poll_max={max_stored_poll_ms:.2}, missing_req={after_missing_req_ms:.2}, missing_poll_max={max_missing_poll_ms:.2}, changed_req={after_changed_req_ms:.2}, changed_poll_max={max_changed_poll_ms:.2}"
    );
}

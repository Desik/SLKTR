//! Debug-only headless snapshot and verification staging hooks.
//!
//! Every function here runs only when the RUNE host is headless and the matching `SLKTR_*`
//! environment variable is set, so a normal window never executes them. Release builds do not
//! compile this module at all.

use crate::audio::capture::CaptureState;
use crate::audio::clock::ClockFrame;
use crate::audio::input::INPUT_WAVEFORM_BINS;
use crate::audio::meter::MeterFrame;
use crate::crate_list::{CrateEntry, MediaKind, scan_folder};
use crate::diagnostics::LogCategory;
use crate::library::LibraryState;
use crate::midi::MidiEvent;
use crate::midi::mapping::MidiAction;
use crate::params::{ParamId, ParamStore};
use crate::preset::{self, ConsoleMode, FullRowId, LayoutMode, UnitSlotId};
use crate::smart_crate::{MatchMode, SmartCrate, SmartCrateRule, TextMatchOp};
use crate::track_meta::{
    BeatGrid, FileFingerprint, HotCue, LibrarySidebarSelection, MusicalKey, TrackAnalysis,
};
use crate::ui::settings::{DiagnosticsPage, SettingsTab};
use crate::{
    BulkAnalysisJob, LibraryMenu, MasterSideMode, PendingModal, RecordingUi, State, recording,
};
use slktr_core::i18n::{Text, TextKey};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

/// Snapshot / verification hook: stage a cue marker, an A/B loop band and Loop-off playback so
/// the waveform markers and remaining-time warning can be captured headlessly. Never runs in a
/// real window.
pub(crate) fn apply_transport_stage(params: &ParamStore) {
    if !rune::is_headless() || std::env::var("SLKTR_STAGE_TRANSPORT").is_err() {
        return;
    }
    params.set_bool(ParamId::DECK_LOOP, false);
    params.set(ParamId::DECK_CUE_SECONDS, 2.5);
    params.set(ParamId::DECK_LOOP_START_SECONDS, 5.0);
    params.set(ParamId::DECK_LOOP_END_SECONDS, 9.0);
    params.set_bool(ParamId::DECK_LOOP_AB, false);
}

/// Headless debug snapshot staging: `SLKTR_LIVE_PREVIEW=1` shows a populated LIVE Deck A
/// (device identity, 25 ms stream readout, OK health, partial stereo meters and a scrolling peak
/// waveform) without opening a capture device. Never active in release builds or normal windows.
pub(crate) fn live_preview_enabled() -> bool {
    rune::is_headless()
        && std::env::var("SLKTR_LIVE_PREVIEW")
            .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("seeded"))
}

pub(crate) fn apply_live_preview_env(state: &mut State) {
    if !live_preview_enabled() {
        return;
    }
    state.source_override = true;
    state.params.set(ParamId::DECK_A_SOURCE, 1.0);
    state.settings.deck_a_input_device = Some("CABLE-B Output (VB-Audio Cable B)".into());
    state.deck_input_status[0] =
        CaptureState::open("CABLE-B Output (VB-Audio Cable B)", false, false);
    state.live_input_info[0].set("48 kHz · STEREO · 25 ms");
    state.live_input_meter_hold[0] = [0.72, 0.58];
    state.live_input_meters[0][0].set(0.72);
    state.live_input_meters[0][1].set(0.58);
    state.live_input_peak_hold[0] = [0.88, 0.74];
    state.live_input_segments[0][0].update(0.72, 0.88);
    state.live_input_segments[0][1].update(0.58, 0.74);
    state.live_input_waveform[0] = live_preview_waveform();
    if let Ok(mut shared) = state.live_input_waveform_shared[0].lock() {
        *shared = state.live_input_waveform[0];
    }
    state.live_input_wave_rev[0].bump();
    state.deck_input_underruns[0] = 0;
    state.deck_input_overruns[0] = 0;
    state.live_input_stats[0].set("UR 0 · OR 0");
    state.live_input_clip[0] = false;
    state.live_preset_active[0] = Some(3);
}

/// True while `SLKTR_STAGE_MIC=fallback` shows a made-up microphone, so the real state does not
/// replace it. Headless only.
pub(crate) fn mic_stage_enabled() -> bool {
    rune::is_headless() && std::env::var("SLKTR_STAGE_MIC").is_ok_and(|value| value == "fallback")
}

/// `SLKTR_STAGE_ASK=exit` shows the question before SLKTR closes, and `SLKTR_STAGE_MIC=fallback` a
/// microphone that took the place of another one. Headless only.
pub(crate) fn apply_ask_stage_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    if mic_stage_enabled() {
        state.mic_input_status = CaptureState::open("USB Microphone", false, true);
    }
    if std::env::var("SLKTR_STAGE_ASK").is_ok_and(|value| value == "exit") {
        state.ask(PendingModal::Exit);
    }
}

/// Snapshot / verification hook: `SLKTR_DJ_STAGE=1` launches headless in DJ Mode with both
/// decks populated (140 BPM / 8A + 71.5 BPM / 8B), beatgrids, colored hot cues, loop overlay,
/// realistic GR/meters and independent L/R clip state. Headless only.
pub(crate) fn apply_dj_stage_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    let Ok(stage) = std::env::var("SLKTR_DJ_STAGE") else {
        return;
    };
    let stage = stage.trim();
    if stage.is_empty() {
        return;
    }

    state.settings.console_mode = if stage.eq_ignore_ascii_case("selector") {
        ConsoleMode::Selector
    } else {
        ConsoleMode::Dj
    };
    state.master_side_mode = [MasterSideMode::for_console_mode(state.settings.console_mode); 2];
    if let Ok(lib) = std::env::var("SLKTR_DJ_LIBRARY") {
        state.library_visible = !matches!(
            lib.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        );
    }
    if let Ok(queue) = std::env::var("SLKTR_STAGE_QUEUE") {
        state.queue_panel_open = !matches!(
            queue.trim().to_ascii_lowercase().as_str(),
            "" | "0" | "false" | "off" | "no"
        );
    }
    if let Ok(w) = std::env::var("SLKTR_STAGE_QUEUE_W")
        && let Ok(width) = w.parse::<u16>()
    {
        state.queue_width = width as f32;
    }
    if let Ok(width) = std::env::var("SLKTR_STAGE_SIDEBAR_W")
        && let Ok(parsed) = width.trim().parse::<f32>()
    {
        state.sidebar_width = parsed.clamp(
            f32::from(preset::SIDEBAR_WIDTH_MIN),
            f32::from(preset::SIDEBAR_WIDTH_MAX),
        );
    }
    state.settings.sampler_hidden = false;
    if stage == "empty" {
        state.library = LibraryState::new();
        state.rebuild_library_cache();
        state.status = "Add a folder or import crates to get started.".into();
        return;
    }
    let _ = state.engine.load_demo_deck(1);
    let fingerprint = FileFingerprint::default();

    let dur_a = state.engine.duration_deck_seconds(0).max(1.0);
    let dur_b = state.engine.duration_deck_seconds(1).max(1.0);
    state.deck_durations = [dur_a, dur_b];
    state.deck_generations = [
        state.engine.deck_load_generation(0),
        state.engine.deck_load_generation(1),
    ];
    state.deck_names = [
        "SLKTR demo riddim".to_owned(),
        "King Tubby Meets Rockers".to_owned(),
    ];
    state.deck_artists = ["Desik".to_owned(), "King Tubby".to_owned()];

    let pos_a = (dur_a * 0.36).clamp(0.4, (dur_a - 0.5).max(0.4));
    let pos_b = (dur_b * 0.28).clamp(0.4, (dur_b - 0.5).max(0.4));
    state.engine.seek_deck_seconds(0, pos_a);
    state.engine.seek_deck_seconds(1, pos_b);
    state.deck_positions = [pos_a, pos_b];
    state.live_playhead_seconds[0].store(pos_a.to_bits(), Ordering::Relaxed);
    state.live_playhead_seconds[1].store(pos_b.to_bits(), Ordering::Relaxed);
    state.last_zoom_position = [pos_a, pos_b];

    let cue_colors = [0x22E55E, 0xFF2E2E, 0x3FA9FF, 0xFFB000];
    let cue_fractions_a = [0.12, 0.36, 0.64, 0.86];
    let cue_labels_a = ["Intro", "Drop", "Break", "Outro"];
    let path_a = PathBuf::from("staged://dj-deck-a.wav");
    let mut analysis_a = TrackAnalysis::new(fingerprint);
    analysis_a.set_bpm(140.0, 0.94);
    analysis_a.beat_grid = BeatGrid::constant(140.0, 0.16);
    analysis_a.downbeat_offset = 0.16;
    if let Some(key) = MusicalKey::parse("8A") {
        analysis_a.set_key(key, 0.90);
    }
    analysis_a.hot_cues = cue_fractions_a
        .into_iter()
        .zip(cue_colors)
        .zip(cue_labels_a)
        .enumerate()
        .map(|(slot, ((fraction, color), label))| HotCue {
            index: slot as u8,
            position_seconds: dur_a * fraction,
            label: Some(label.to_owned()),
            color: Some(color),
        })
        .collect();
    state
        .analysis_cache
        .insert(path_a.clone(), fingerprint, analysis_a);
    state.deck_track_paths[0] = Some(path_a.clone());
    state.publish_deck_analysis(0, &path_a);

    let path_b = PathBuf::from("staged://dj-deck-b.wav");
    let mut analysis_b = TrackAnalysis::new(fingerprint);
    analysis_b.set_bpm(71.5, 0.89);
    analysis_b.beat_grid = BeatGrid::constant(71.5, 0.22);
    analysis_b.downbeat_offset = 0.22;
    if let Some(key) = MusicalKey::parse("8B") {
        analysis_b.set_key(key, 0.86);
    }
    analysis_b.hot_cues = [0.10, 0.34, 0.62, 0.84]
        .into_iter()
        .zip(cue_colors)
        .enumerate()
        .map(|(slot, (fraction, color))| HotCue {
            index: slot as u8,
            position_seconds: dur_b * fraction,
            label: Some(format!("Cue {}", slot + 1)),
            color: Some(color),
        })
        .collect();
    state
        .analysis_cache
        .insert(path_b.clone(), fingerprint, analysis_b);
    state.deck_track_paths[1] = Some(path_b.clone());
    state.publish_deck_analysis(1, &path_b);

    state.staged_clock = Some(ClockFrame {
        available: true,
        active_master: 0,
        master_bpm: 140.0,
        master_beat_phase: 0.36,
        master_bar_phase: 0.09,
        deck_bpm: [140.0, 71.5],
        sync: [false, false],
        key_lock: [false, true],
        phase_locked: [true, false],
        deck_beat_phase: [0.36, 0.72],
        deck_bar_phase: [0.09, 0.43],
        deck_phase_available: [true, true],
        echo_clock_sync: false,
    });
    state.staged_meters = Some(MeterFrame {
        peak_l: 0.78,
        peak_r: 0.62,
        rms_l: 0.56,
        rms_r: 0.44,
        gain_reduction_db: 0.6,
        // Lights two cells of the limiter bar in staged captures.
        limiter_gain_reduction_db: 2.0,
        clipped: true,
        clipped_l: true,
        clipped_r: false,
        ..MeterFrame::default()
    });
    state.last_active_master = 0;
    state.last_phase_locked = [true, false];
    state.live_clock_bpm[0].set("140.0 BPM");
    state.live_clock_bpm[1].set("71.5 BPM");
    state.params.set_bool(ParamId::DECK_MASTERS[0], true);
    state.params.set_bool(ParamId::DECK_KEY_LOCKS[1], true);
    state.params.set_bool(ParamId::DECK_MONITOR_CUES[0], true);
    state.deck_quantize = [true; 2];
    state.params.set_bool(ParamId::DECK_LOOP_ABS[1], true);
    state
        .params
        .set(ParamId::DECK_LOOP_STARTS[1], (dur_b * 0.22) as f32);
    state
        .params
        .set(ParamId::DECK_LOOP_ENDS[1], (dur_b * 0.52) as f32);
    state.live_zoom_wave_rev[0].bump();
    state.live_zoom_wave_rev[1].bump();

    // Seed Unified Library fixture for headless verification (`SLKTR_DJ_STAGE=5000` seeds 5,142
    // tracks for the 5,000+ track virtualization stress view; `dj`/`1` seeds a realistic 24-track
    // dub/reggae collection).
    let stress_count: Option<usize> = if stage.eq_ignore_ascii_case("5000") {
        Some(5_142)
    } else if let Ok(n) = stage.parse::<usize>()
        && n >= 100
    {
        Some(n)
    } else {
        None
    };
    let seed_count = stress_count.unwrap_or(24);
    state.library = LibraryState::new();
    // Put Deck A and Deck B staged tracks at the top of the Unified Library so `DECK A` and
    // `DECK B` status badges appear immediately on row 0 and row 1.
    state.library.entries.push(CrateEntry {
        path: path_a.clone(),
        title: "SLKTR demo riddim".to_owned(),
        artist: Some("Desik".to_owned()),
        format: "WAV".to_owned(),
        duration: Some(272.0),
        media_kind: MediaKind::Audio,
        thumb_hash: None,
    });
    state.library.entries.push(CrateEntry {
        path: path_b.clone(),
        title: "King Tubby Meets Rockers".to_owned(),
        artist: Some("King Tubby".to_owned()),
        format: "WAV".to_owned(),
        duration: Some(198.0),
        media_kind: MediaKind::Audio,
        thumb_hash: None,
    });
    state
        .library
        .seed_stress_fixture(seed_count.saturating_sub(2), &mut state.analysis_cache);
    if state.queue_panel_open {
        state.library.prepare = state
            .library
            .entries
            .iter()
            .skip(2)
            .take(3)
            .map(|e| e.path.clone())
            .collect();
        state.library.invalidate_indexes();
    }
    if let Some(played_entry) = state.library.entries.get(4) {
        let played_path = played_entry.path.clone();
        state.library.mark_played(&played_path);
    }
    // `SLKTR_STAGE_MISSING=1`: two folder tracks whose files are gone.
    if std::env::var_os("SLKTR_STAGE_MISSING").is_some() {
        let gone = state.library.entries.iter().skip(5).take(2);
        let gone: Vec<_> = gone.map(|entry| entry.path.clone()).collect();
        state.library.set_missing_files(&gone);
    }
    state.rebuild_library_cache();

    if stage == "analysis" {
        state.select_library_row(2, false, false);
        if let Some(path) = state.library_path(2) {
            state.open_library_menu(LibraryMenu::Track(path), 838., 480.);
        }
        state.bulk_analysis = Some(BulkAnalysisJob {
            receiver: None,
            total_hint: 24,
            total: 24,
            completed: 9,
            collector_done: true,
        });
        state.status = "Analyzing library tracks.".into();
        return;
    }
    if let Ok(autodj_stage) = std::env::var("SLKTR_STAGE_AUTODJ") {
        let mode = autodj_stage.trim().to_ascii_lowercase();
        if !matches!(mode.as_str(), "" | "0" | "false" | "off" | "no") {
            state.queue_panel_open = true;
            state.params.set(ParamId::CROSSFADER, -0.75);
            state.params.set_bool(ParamId::DECK_LOOPS[0], false);
            state.params.set_bool(ParamId::DECK_LOOP_ABS[0], false);
            state.params.set_bool(ParamId::DECK_LOOP_ABS[1], false);
            state.engine.play_deck(0);
            state.engine.pause_deck(1);
            state.deck_playing = [true, false];
            state.library.prepare.clear();
            state.library.prepare.push(path_b.clone());
            for entry in state.library.entries.iter().skip(2).take(2) {
                state.library.prepare.push(entry.path.clone());
            }
            state.library.invalidate_indexes();
            state.autodj.config.auto_enabled = true;
            if mode == "armed" {
                if let Some(clock) = state.staged_clock.as_mut() {
                    clock.deck_bar_phase[0] = 0.30;
                }
                state.deck_next_press(0);
            }
            state.rebuild_library_cache();
            state.status = "AutoDJ: ON.".into();
            return;
        }
    }
    state.status = if let Some(n) = stress_count {
        format!("Phase 3 stress fixture active ({n} virtualized tracks, 140.0 BPM / 8A).").into()
    } else {
        TextKey::StatusLibraryReady.into()
    };
}

/// `SLKTR_STAGE_SETTINGS=<tab>` opens Settings on that tab for a headless screenshot.
/// `SLKTR_STAGE_KEYBIND_CONFLICT=1` also stages an active keybind conflict on the Keybinds tab.
pub(crate) fn apply_settings_stage_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    let flag = |name: &str| {
        std::env::var(name).is_ok_and(|value| matches!(value.trim(), "1" | "true" | "yes"))
    };
    if flag("SLKTR_STAGE_MIRRORED") {
        state.settings.layout_config.mirrored_decks = true;
    }
    if flag("SLKTR_STAGE_QUICK_SAVE") {
        state.settings.record_quick_save = true;
    }
    // `SLKTR_STAGE_MP3=missing`, `wrong` or a path that FFmpeg was found at.
    #[cfg(debug_assertions)]
    if let Ok(found) = std::env::var("SLKTR_STAGE_MP3") {
        use slktr_core::recording::export::{EncoderState, Mp3Program};
        let (program, answer) = match &*found {
            "missing" => (Mp3Program::Lame, EncoderState::Missing),
            "wrong" => (Mp3Program::Lame, EncoderState::Wrong("encoder.exe".into())),
            path => (Mp3Program::Ffmpeg, EncoderState::Ready(path.into())),
        };
        state.settings.mp3_encoder.program = program;
        state.encoder_check =
            crate::recording::export::EncoderCheck::stage(&state.settings.mp3_encoder, answer);
    }
    if flag("SLKTR_STAGE_MULTITRACK") {
        state.settings.record_multitrack = true;
    }
    if flag("SLKTR_STAGE_LAYOUT_REORDERED") {
        let layout = &mut state.settings.layout_config;
        layout.unit_slots = vec![
            UnitSlotId::DubSiren,
            UnitSlotId::DubFilter,
            UnitSlotId::TapeEcho,
            UnitSlotId::AuxPunch,
            UnitSlotId::Reverb,
            UnitSlotId::Mic,
        ];
        layout.full_rows = vec![FullRowId::FxRack, FullRowId::Library, FullRowId::Sampler];
    }
    // Not saved: the capture must not change the settings it was started with.
    if let Ok(slug) = std::env::var("SLKTR_STAGE_SKIN") {
        state.select_skin(&slug);
    }
    if let Ok(stage) = std::env::var("SLKTR_STAGE_SETTINGS") {
        let stage = stage.trim().to_ascii_lowercase();
        let (slug, page) = stage.split_once(':').unwrap_or((&stage, ""));
        if let Some(tab) = SettingsTab::from_slug(slug) {
            state.open_settings(tab);
            #[cfg(debug_assertions)]
            if matches!(tab, SettingsTab::Library | SettingsTab::Backup) {
                state.stage_care(page);
            }
            if tab == SettingsTab::Diagnostics {
                if page == "assisted"
                    || std::env::var("SLKTR_STAGE_DIAGNOSTICS_PAGE")
                        .is_ok_and(|value| value.trim().eq_ignore_ascii_case("assisted"))
                {
                    state.settings_ui.diagnostics_page = DiagnosticsPage::AssistedTest;
                }
                stage_diagnostic_log(state);
            }
        }
    }
    if std::env::var("SLKTR_STAGE_KEYBIND_CONFLICT")
        .is_ok_and(|value| matches!(value.trim(), "1" | "true" | "yes"))
    {
        state.stage_keybind_conflict();
    }
}

/// A few representative entries, so a Diagnostics capture shows a populated log.
fn stage_diagnostic_log(state: &State) {
    let log = &state.diagnostics_log;
    log.clear();
    log.info(LogCategory::Config, "Settings exported.");
    log.warn(
        LogCategory::Midi,
        "MIDI input DDJ-400 is not connected. Waiting for it.",
    );
    log.error(
        LogCategory::Skin,
        "Could not load skin night-shift: invalid skin colour \"#12\" (expected #RRGGBB). Using Matte.",
    );
}

/// Snapshot / verification hook for the bottom utility bar: `SLKTR_STAGE_FOOTER=recording`,
/// `pending`, `recovered`, `discard`, `low`, `stopped` or `crowded` (recording with little space,
/// blocked AutoDJ, a running analysis and a very long status at once). Headless only.
pub(crate) fn apply_footer_stage_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    let Ok(stage) = std::env::var("SLKTR_STAGE_FOOTER") else {
        return;
    };
    let gigabyte = 1_000_000_000;
    let view = &mut state.recording_view;
    view.progress.bytes_per_second = 384_000;
    view.progress.free_bytes = Some(212 * gigabyte);
    view.waiting_seconds = 3_754.0;
    view.waiting_bytes = 1_441_536_000;
    view.progress.multitrack = std::env::var_os("SLKTR_STAGE_MULTITRACK").is_some();
    view.progress.markers = 2;
    state.recording = match stage.trim() {
        "pending" => RecordingUi::Pending(1),
        "recording" => RecordingUi::Capturing(3_754),
        "recovered" => {
            state.status = recording::waiting_message(3_754.0, 1);
            RecordingUi::Pending(1)
        }
        "discard" => {
            state.ask(PendingModal::DiscardRecording(1));
            RecordingUi::Pending(1)
        }
        "low" => {
            state.status = recording::space_message(4);
            view.progress.free_bytes = Some(208_000_000);
            RecordingUi::Capturing(3_754)
        }
        "stopped" => {
            state.status = recording::stop_message(&crate::audio::engine::StoppedTake {
                id: Some(1),
                seconds: 3_754.0,
                bytes: 0,
                lost_seconds: 0.0,
                reason: crate::audio::engine::StopReason::DiskFull,
                error: None,
            });
            RecordingUi::Pending(1)
        }
        "crowded" => {
            state.autodj.config.auto_enabled = true;
            state.params.set_bool(ParamId::DECK_LOOPS[0], true);
            state.bulk_analysis = Some(BulkAnalysisJob {
                receiver: None,
                total_hint: 5_142,
                total: 5_142,
                completed: 1_309,
                collector_done: true,
            });
            state.status = concat!(
                "Crate A scan complete: 5142 new track(s). Folder is very large; results were ",
                "capped. Skipped 12 unreadable entries. Next: Roots And Culture Selection Three"
            )
            .into();
            state.recording_view.progress.free_bytes = Some(208_000_000);
            RecordingUi::Capturing(171)
        }
        _ => return,
    };
}

/// Snapshot / verification hook for the export window: `SLKTR_STAGE_EXPORT=files`, `tracklist`,
/// `replace`, `running`, `hidden`, `exported`, `failed`, `gone`, `done` or `mp3only`.
/// `SLKTR_STAGE_MULTITRACK` and `SLKTR_STAGE_96K` change the take. Headless only.
pub(crate) fn apply_export_stage_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    let Ok(stage) = std::env::var("SLKTR_STAGE_EXPORT") else {
        return;
    };
    let multitrack = std::env::var_os("SLKTR_STAGE_MULTITRACK").is_some();
    let rate = if std::env::var_os("SLKTR_STAGE_96K").is_some() {
        96_000
    } else {
        48_000
    };
    recording::export::stage(state, stage.trim(), multitrack, rate);
}

/// Snapshot / verification hook for the import and export window. The stages are in
/// `transfer/staging.rs`, and `merge@es` shows one in Spanish. Headless only, and never on real
/// folders.
pub(crate) fn apply_transfer_stage_env(state: &mut State) {
    if rune::is_headless()
        && let Ok(stage) = std::env::var("SLKTR_STAGE_TRANSFER")
    {
        let stage = stage.trim();
        let spanish = stage.strip_suffix("@es");
        if spanish.is_some() {
            state.settings.locale = slktr_core::tooltips::Locale::Es;
        }
        state.stage_transfer(spanish.unwrap_or(stage));
    }
}

fn live_preview_waveform() -> [f32; INPUT_WAVEFORM_BINS] {
    std::array::from_fn(|index| {
        let t = index as f32 / (INPUT_WAVEFORM_BINS - 1) as f32;
        let intro = ((t - 0.07) / 0.05).clamp(0.0, 1.0);
        let outro = ((0.95 - t) / 0.05).clamp(0.0, 1.0);
        let body = intro.min(outro);
        let beat = 0.35 + 0.65 * (t * 31.0 * std::f32::consts::TAU).sin().abs();
        let phrase = 0.55 + 0.45 * (t * 7.0 * std::f32::consts::TAU).sin().abs();
        let ripple = 0.82 + 0.18 * (index as f32 * 0.73).sin();
        let idle = 0.06 + 0.04 * (index as f32 * 0.31).sin();
        (idle + body * beat * phrase * ripple * 0.72).clamp(0.02, 0.96)
    })
}

/// Snapshot / verification hook: `SLKTR_DECK_A_SOURCE` and `SLKTR_DECK_B_SOURCE`
/// accept `file` or `live`. Capture is intentionally not opened for this UI-only override.
pub(crate) fn apply_source_env(params: &ParamStore) -> bool {
    let mut overridden = false;
    for (deck, variable) in ["SLKTR_DECK_A_SOURCE", "SLKTR_DECK_B_SOURCE"]
        .into_iter()
        .enumerate()
    {
        let Ok(value) = std::env::var(variable) else {
            continue;
        };
        overridden = true;
        let source = if value.eq_ignore_ascii_case("live") {
            1.0
        } else {
            0.0
        };
        params.set(ParamId::DECK_SOURCES[deck], source);
    }
    overridden
}

/// Snapshot / verification hook: `SLKTR_LEARN_STAGE=mapped` opens Learn with Deck B play
/// pause selected and a successful channel-2 Note confirmation. Headless runs only.
pub(crate) fn apply_learn_stage_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    let Ok(stage) = std::env::var("SLKTR_LEARN_STAGE") else {
        return;
    };
    if !state.learn.active() {
        state.learn.toggle();
    }
    if stage.eq_ignore_ascii_case("mapped") {
        state.learn.arm_action(MidiAction::DeckPlayPause(1));
        state.learn.confirm(
            MidiEvent::Note {
                channel: 2,
                note: 0,
                velocity: 127,
            },
            true,
        );
    }
}

/// Snapshot / verification hook: `SLKTR_CRATE_ROOT` scans a folder synchronously and opens
/// the drawer with the whole tree expanded. `SLKTR_CRATE_DECK` chooses `a` (default) or
/// `b`. Headless runs only, so a normal window never touches the user's crate on launch.
pub(crate) fn apply_crate_stage_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    let Ok(root) = std::env::var("SLKTR_CRATE_ROOT") else {
        return;
    };
    let deck = match std::env::var("SLKTR_CRATE_DECK") {
        Ok(value) if value.eq_ignore_ascii_case("b") => 1,
        _ => 0,
    };
    let deck = if state.settings.layout == LayoutMode::SingleDeck {
        0
    } else {
        deck
    };
    let scan = scan_folder(Path::new(&root));
    if let Some(error) = &scan.root_error {
        state.status = Text::from(format!("Crate staging could not read {root}: {error}"));
        return;
    }
    let added = state.crate_for_mut(deck).add_scan(scan);
    state.crate_for_mut(deck).expand_all();
    if let Some(row) = state
        .crate_for(deck)
        .visible_rows()
        .iter()
        .position(|row| row.track_index().is_some())
    {
        state.crate_for_mut(deck).select_visible(row);
    }
    state.library_visible = true;
    state.crate_deck = deck;
    state.status = Text::from(format!(
        "Crate {} staged: {added} track(s) from {root}",
        if deck == 0 { "A" } else { "B" }
    ));
}

/// Snapshot / verification hook: `SLKTR_STAGE_SMART_CRATES=sidebar|modal` seeds genre, riddim
/// and tag metadata on the staged DJ fixture tracks, adds three representative Smart Crates and
/// selects "140 Dub / Steppers". `modal` also opens its Rule Builder. Headless and debug only.
pub(crate) fn apply_smart_crate_stage_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    let Ok(stage) = std::env::var("SLKTR_STAGE_SMART_CRATES") else {
        return;
    };
    let stage = stage.trim().to_ascii_lowercase();
    if !matches!(stage.as_str(), "sidebar" | "modal") {
        return;
    }

    let entries: Vec<PathBuf> = state
        .library
        .entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    for (index, path) in entries.iter().enumerate() {
        let (genre, riddim, tags): (&str, &str, &[&str]) = match index {
            0 => (
                "Dub / Steppers",
                "Steppers",
                &["Roots", "Dub", "Steppers", "140"],
            ),
            1 => ("Dub / Roots", "Roots", &["Roots", "Dub", "Vocal"]),
            _ => match index % 4 {
                0 => ("Dub / Steppers", "Steppers", &["Roots", "Dub", "Steppers"]),
                1 => ("Dub / Roots", "Roots", &["Roots", "Dub"]),
                2 => ("Reggae / Roots", "Rockers", &["Roots", "Vocal", "Dub"]),
                _ => ("Jungle", "Amen", &["Jungle", "Riddim"]),
            },
        };
        state.analysis_cache.set_track_tags(
            path,
            Some(genre.to_owned()),
            Some(riddim.to_owned()),
            tags.iter().map(|tag| (*tag).to_owned()).collect(),
        );
        if (index == 0 || (index >= 2 && index.is_multiple_of(4)))
            && let Some(analysis) = state.analysis_cache.get_mut(path)
        {
            analysis.set_bpm(140.0, 0.94);
            if let Some(key) = MusicalKey::parse("8A") {
                analysis.set_key(key, 0.90);
            }
        }
    }
    state.library.invalidate_analysis();

    let definitions = [
        SmartCrate {
            id: String::new(),
            name: "140 Dub / Steppers".to_owned(),
            match_mode: MatchMode::All,
            rules: vec![
                SmartCrateRule::Bpm {
                    min: Some(138.0),
                    max: Some(142.0),
                    half_double: true,
                },
                SmartCrateRule::Key {
                    key: "8A".to_owned(),
                    harmonic: true,
                },
                SmartCrateRule::RiddimTag {
                    op: TextMatchOp::Contains,
                    value: "dub".to_owned(),
                },
            ],
        },
        SmartCrate {
            id: String::new(),
            name: "Roots 8A Harmonic".to_owned(),
            match_mode: MatchMode::All,
            rules: vec![
                SmartCrateRule::Key {
                    key: "8A".to_owned(),
                    harmonic: true,
                },
                SmartCrateRule::RiddimTag {
                    op: TextMatchOp::Contains,
                    value: "roots".to_owned(),
                },
            ],
        },
        SmartCrate {
            id: String::new(),
            name: "Dub Weapons".to_owned(),
            match_mode: MatchMode::Any,
            rules: vec![
                SmartCrateRule::Genre {
                    op: TextMatchOp::Contains,
                    value: "dub".to_owned(),
                },
                SmartCrateRule::RiddimTag {
                    op: TextMatchOp::Contains,
                    value: "steppers".to_owned(),
                },
            ],
        },
    ];
    for smart_crate in definitions {
        let name = smart_crate.name.clone();
        if state
            .library
            .smart_crates
            .iter()
            .any(|existing| existing.name.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        let _ = state.library.add_smart_crate(smart_crate);
    }

    let Some(id) = state
        .library
        .smart_crates
        .iter()
        .find(|smart_crate| smart_crate.name == "140 Dub / Steppers")
        .map(|smart_crate| smart_crate.id.clone())
    else {
        return;
    };
    state.library_selection = LibrarySidebarSelection::SmartCrate(id.clone());
    if stage == "sidebar" {
        state.settings.sampler_hidden = true;
    }
    state.library.invalidate_indexes();
    state.rebuild_library_cache();
    if stage == "modal" {
        state.open_smart_crate_modal_edit(&id);
    }
    let count = state.smart_crate_count(&id);
    state.status = Text::from(format!(
        "Smart Crate staged: 140 Dub / Steppers ({count} tracks)."
    ));
}

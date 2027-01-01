//! The settings that `State` mirrors at runtime: the active skin palette, panel visibility and
//! MIDI learn options. Also portable `slktr-settings.json` export and import.

#![forbid(unsafe_code)]

use slktr_core::i18n::Text;
use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
use std::path::{Path, PathBuf};

use rune::{FileDialogOptions, Tx};
use slktr_core::asio_detect::AudioBackend;
use slktr_core::audio::dvs::DvsMode;
use slktr_core::audio::routing::AudioRoutingConfig;
use slktr_core::params::ParamId;
use slktr_core::portable::{
    ImportSummary, export_from_config_dir, import_into_config_dir, read_portable_file,
    write_portable_file,
};
use slktr_ui::skin::{SkinFile, load_skin_file};
use slktr_ui::theme::{MATTE, Palette};

use crate::diagnostics::LogCategory;
use crate::preset::{self, AppSettings, Theme, config_dir, normalize_skin_id};
use crate::ui::settings::SettingsTab;
use crate::{MasterSideMode, State, deck_text, dvs};

/// Where the user's own skin files are kept.
pub(crate) fn skins_dir() -> PathBuf {
    config_dir().join("skins")
}

fn builtin_theme(slug: &str) -> Option<Theme> {
    Theme::ALL.into_iter().find(|theme| theme.key() == slug)
}

/// Whether a skin file with this id can be selected: the id survives being saved, and it does not
/// stand for a built-in skin.
fn usable_skin_id(id: &str) -> bool {
    let slug = normalize_skin_id(id);
    slug == id.to_ascii_lowercase() && builtin_theme(&slug).is_none()
}

fn skin_paths(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .collect();
    paths.sort();
    paths
}

/// The skins folder: what can be selected, and the files left out with the reason.
struct SkinScan {
    skins: Vec<(SkinFile, Palette)>,
    rejected: Vec<(PathBuf, String)>,
}

fn scan_skins(dir: &Path) -> SkinScan {
    let mut skins: Vec<(SkinFile, Palette)> = Vec::new();
    let mut rejected = Vec::new();
    for path in skin_paths(dir) {
        let reason = match load_skin_file(&path) {
            Err(error) => error.to_string(),
            Ok((file, _)) if !usable_skin_id(&file.id) => {
                format!("the id {:?} is not allowed for a custom skin", file.id)
            }
            Ok((file, _))
                if skins
                    .iter()
                    .any(|(other, _)| other.id.eq_ignore_ascii_case(&file.id)) =>
            {
                format!("another file already uses the id {:?}", file.id)
            }
            Ok(skin) => {
                skins.push(skin);
                continue;
            }
        };
        rejected.push((path, reason));
    }
    skins.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    SkinScan { skins, rejected }
}

/// The user skins that can be selected, one per id, by name. Broken files are left out.
pub(crate) fn scan_user_skins(dir: &Path) -> Vec<(SkinFile, Palette)> {
    scan_skins(dir).skins
}

/// Finds the skin `slug` in `dir`: `<slug>.json`, or else any file with that id.
fn load_user_skin(dir: &Path, slug: &str) -> Result<(SkinFile, Palette), String> {
    let direct = dir.join(format!("{slug}.json"));
    let direct = direct.is_file().then(|| load_skin_file(&direct));
    if let Some(Ok((file, palette))) = &direct
        && file.id.eq_ignore_ascii_case(slug)
    {
        return Ok((file.clone(), *palette));
    }
    if let Some(found) = skin_paths(dir)
        .iter()
        .filter_map(|path| load_skin_file(path).ok())
        .find(|(file, _)| file.id.eq_ignore_ascii_case(slug))
    {
        return Ok(found);
    }
    match direct {
        Some(loaded) => loaded.map_err(|error| error.to_string()),
        None => Err(format!("no skin file for {slug:?} in the skins folder")),
    }
}

/// What an imported audio setup could not switch at once.
#[derive(Default)]
struct ImportedAudio {
    /// Routing that differs from what is running. It waits for APPLY.
    pending: Option<AudioRoutingConfig>,
    /// Decks that play, so their input and DVS settings were kept.
    held: [bool; 2],
}

impl State {
    /// Writes each broken skin file to Diagnostics once. A file that was fixed and breaks again
    /// is written again.
    pub(crate) fn report_broken_skins(&mut self, dir: &Path) {
        let rejected = scan_skins(dir).rejected;
        for (path, reason) in &rejected {
            if !self.reported_skins.contains(path) {
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.diagnostics_log.warn(
                    LogCategory::Skin,
                    format!(
                        "Skin file {} is left out: {reason}.",
                        name.to_string_lossy()
                    ),
                );
            }
        }
        self.reported_skins = rejected.into_iter().map(|(path, _)| path).collect();
    }

    /// Saves the settings and reports a failure.
    pub(crate) fn save_settings(&mut self) {
        if let Err(error) = preset::save_settings(&self.settings) {
            self.status = say::StatusSettingsSaveFailed {
                error: reason(&error),
            }
            .say();
            self.diagnostics_log
                .error(LogCategory::Config, self.status.en());
        }
    }

    // ── Skin ─────────────────────────────────────────────────────────────────────────────────

    /// Loads the palette of the selected skin. A skin that cannot be loaded shows as Matte.
    pub(crate) fn reload_active_palette(&mut self) {
        self.reload_active_palette_from(&skins_dir());
    }

    fn reload_active_palette_from(&mut self, dir: &Path) {
        let slug = self.settings.effective_skin_id();
        let (palette, name) = if let Some(theme) = builtin_theme(&slug) {
            (*crate::ui::theme::palette(theme), theme.label().to_owned())
        } else {
            match load_user_skin(dir, &slug) {
                Ok((file, palette)) => (palette, file.name),
                Err(error) => {
                    self.diagnostics_log.warn(
                        LogCategory::Skin,
                        format!("Could not load skin {slug}: {error}. Using Matte."),
                    );
                    (MATTE, Theme::Matte.label().to_owned())
                }
            }
        };
        self.active_palette = palette;
        self.active_skin_name = name;
        // These canvases redraw only when their revision moves.
        for deck in 0..2 {
            self.live_zoom_wave_rev[deck].bump();
            self.live_input_wave_rev[deck].bump();
            self.live_dvs_platter_rev[deck].bump();
        }
    }

    /// Selects a skin without saving.
    pub(crate) fn select_skin(&mut self, slug: &str) {
        let slug = normalize_skin_id(slug);
        if let Some(theme) = builtin_theme(&slug) {
            self.settings.theme = theme;
        }
        self.settings.skin_id = Some(slug);
        self.reload_active_palette();
    }

    /// Selects a built-in or user skin and saves the choice.
    pub(crate) fn set_skin_id(&mut self, slug: &str) {
        self.close_dropdown();
        self.select_skin(slug);
        let wanted = self.settings.effective_skin_id();
        let fell_back =
            builtin_theme(&wanted).is_none() && self.active_skin_name == Theme::Matte.label();
        self.status = if fell_back {
            say::MessageCouldNotLoadSkinShowingMatte { skin: &wanted }.say()
        } else {
            say::MessageSkin {
                skin: &self.active_skin_name,
            }
            .say()
        };
        self.save_settings();
    }

    // ── Layout ───────────────────────────────────────────────────────────────────────────────

    /// Shows the panels the saved layout names.
    pub(crate) fn apply_layout_visibility(&mut self) {
        let layout = &self.settings.layout_config;
        self.library_visible = layout.show_library;
        self.fx_visible = layout.show_fx_rack;
        let mic = layout.show_mic;
        // Settings written before `layout_config` hide the sampler with `sampler_hidden` alone.
        self.settings.sampler_hidden |= !layout.show_sampler;
        self.settings.layout_config.show_sampler = !self.settings.sampler_hidden;
        if self.mic_visible != mic {
            self.mic_visible = mic;
            if !mic {
                self.release_mic_ptt_holds();
            }
        }
    }

    /// Writes the settings after a panel was shown or hidden.
    pub(crate) fn save_layout(&mut self) {
        // Tests share one settings folder, and a hidden panel would leak into other tests.
        if !cfg!(test) {
            self.save_settings();
        }
    }

    // ── MIDI learn ───────────────────────────────────────────────────────────────────────────

    pub(crate) fn apply_learn_options(&mut self) {
        self.midi_host.learn_options.fourteen_bit = self.settings.midi.learn_fourteen_bit;
        self.midi_host.learn_options.relative = self.settings.midi.learn_relative;
    }

    /// Keeps the learn options on screen for the next launch.
    pub(crate) fn remember_learn_options(&mut self) {
        self.settings.midi.learn_fourteen_bit = self.midi_host.learn_options.fourteen_bit;
        self.settings.midi.learn_relative = self.midi_host.learn_options.relative;
        if !cfg!(test) {
            self.save_settings();
        }
    }

    // ── Portable settings ────────────────────────────────────────────────────────────────────

    pub(crate) fn export_portable_settings(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: TextKey::DialogExportSettings
                .text(self.settings.locale)
                .into(),
            file_name: Some("slktr-settings.json".into()),
            filters: vec![(
                TextKey::DialogSettingsFiles
                    .text(self.settings.locale)
                    .into(),
                vec!["json".into()],
            )],
            ..Default::default()
        };
        tx.save_file(options, |state: &mut State, result, _| match result {
            Ok(Some(path)) => state.write_portable_settings(&path),
            Ok(None) => state.status = TextKey::MessageSettingsExportCancelled.into(),
            Err(error) => state.portable_failed(
                say::MessageSettingsExportError {
                    error: reason(&error),
                }
                .say(),
            ),
        });
    }

    pub(crate) fn import_portable_settings(&mut self, tx: &mut Tx) {
        if self.settings_import_must_wait() {
            return;
        }
        let options = FileDialogOptions {
            title: TextKey::DialogImportSettings
                .text(self.settings.locale)
                .into(),
            filters: vec![(
                TextKey::DialogSettingsFiles
                    .text(self.settings.locale)
                    .into(),
                vec!["json".into()],
            )],
            ..Default::default()
        };
        tx.open_file(options, |state: &mut State, result, _| match result {
            Ok(Some(path)) => state.read_portable_settings(&path),
            Ok(None) => state.status = TextKey::MessageSettingsImportCancelled.into(),
            Err(error) => state.portable_failed(
                say::MessageSettingsImportError {
                    error: reason(&error),
                }
                .say(),
            ),
        });
    }

    fn portable_failed(&mut self, message: Text) {
        self.diagnostics_log
            .error(LogCategory::Config, message.en());
        self.status = message;
    }

    pub(crate) fn adopt_restored_settings(&mut self, mut settings: AppSettings) {
        let other_program = self.keep_own_mp3_programs(&mut settings);
        // The backup may be older than some of the folders that hold backups.
        let restored = settings.backup_folders.len();
        for folder in std::mem::take(&mut self.settings.backup_folders) {
            crate::library_care::add_backup_folder(&mut settings.backup_folders, folder);
        }
        let changed = other_program || settings.backup_folders.len() > restored;
        let audio = self.adopt_settings(settings);
        self.reload_active_palette();
        if let Some(routing) = audio.pending {
            self.stage_imported_routing(routing);
        }
        if changed {
            self.save_settings();
        }
    }

    /// SLKTR starts these files, so a settings file from someone else must not name them. Returns
    /// whether it named others.
    fn keep_own_mp3_programs(&self, settings: &mut AppSettings) -> bool {
        let (own, other) = (&self.settings.mp3_encoder, &mut settings.mp3_encoder);
        let differs = own.lame != other.lame || own.ffmpeg != other.ffmpeg;
        other.lame.clone_from(&own.lame);
        other.ffmpeg.clone_from(&own.ffmpeg);
        differs
    }

    fn write_portable_settings(&mut self, path: &Path) {
        // The export reads the files, so they must match what is on screen.
        let written = preset::save_settings(&self.settings).and_then(|()| {
            export_from_config_dir(&config_dir(), env!("CARGO_PKG_VERSION"))
                .and_then(|bundle| write_portable_file(path, &bundle))
                .map_err(|error| error.to_string())
        });
        match written {
            Ok(()) => {
                self.status = TextKey::MessageSettingsExported.into();
                self.diagnostics_log
                    .info(LogCategory::Config, self.status.en());
            }
            Err(error) => self.portable_failed(
                say::MessageCouldNotExportTheSettings {
                    error: reason(&error),
                }
                .say(),
            ),
        }
    }

    /// A restore can replace the settings too. The file dialog may have been open when it started.
    fn settings_import_must_wait(&mut self) -> bool {
        let wait = self.library_writes_paused();
        if wait {
            self.status = TextKey::MessageWaitForTheCurrentLibraryJob.into();
        }
        wait
    }

    pub(crate) fn read_portable_settings(&mut self, path: &Path) {
        if self.settings_import_must_wait() {
            return;
        }
        let imported = read_portable_file(path)
            .and_then(|bundle| import_into_config_dir(&config_dir(), &bundle));
        match imported {
            Ok(summary) => self.reload_imported_files(&summary),
            Err(error) => self.portable_failed(
                say::MessageCouldNotImportTheSettings {
                    error: reason(&error),
                }
                .say(),
            ),
        }
    }

    /// Takes the imported files into memory, so that no later save writes the old values back.
    fn reload_imported_files(&mut self, summary: &ImportSummary) {
        let mut audio = ImportedAudio::default();
        if summary.settings {
            match preset::load_settings() {
                Ok(Some(mut settings)) => {
                    // The file can come from another computer, so keep the folders of this one.
                    settings
                        .backup_folders
                        .clone_from(&self.settings.backup_folders);
                    let other_program = self.keep_own_mp3_programs(&mut settings);
                    audio = self.adopt_settings(settings);
                    if other_program {
                        self.save_settings();
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.portable_failed(
                        say::MessageImportedSettingsCouldNotBeRead {
                            error: reason(&error),
                        }
                        .say(),
                    );
                    return;
                }
            }
        }
        match preset::load_default_preset() {
            Ok(preset) => self.user_preset_name = preset.map(|preset| preset.name),
            Err(error) => self.diagnostics_log.warn(LogCategory::Config, error),
        }
        match preset::load_default_mapping() {
            Ok(Some(mapping)) => {
                self.learn.clear_armed();
                self.mapping = mapping;
                // The imported settings already name the preset.
                self.on_mapping_changed(None);
            }
            Ok(None) => {}
            Err(error) => self.diagnostics_log.warn(LogCategory::Midi, error),
        }
        // A replaced skin file may be the selected one.
        self.reload_active_palette();
        self.report_broken_skins(&skins_dir());
        let mut status = say::MessageSettingsImportedMidiPresetSSkin {
            presets: summary.midi_presets,
            skins: summary.skins,
            folder: summary.backup_dir.display().to_string(),
        }
        .say();
        if let Some(routing) = audio.pending
            && self.stage_imported_routing(routing)
        {
            status.push(TextKey::StatusImportedAudioWaits);
        }
        for deck in (0..2).filter(|&deck| audio.held[deck]) {
            let warning = say::MessageIsPlayingSoItsInputAnd {
                deck: deck_text(deck),
            }
            .say();
            self.diagnostics_log.warn(LogCategory::Config, warning.en());
            status.push(" ");
            status.push(warning);
        }
        self.diagnostics_log.info(LogCategory::Config, status.en());
        self.status = status;
    }

    /// Shows an imported routing as unapplied edits on Audio Routing, so APPLY measures it
    /// against what is running. Returns false when nothing is left to apply.
    fn stage_imported_routing(&mut self, routing: AudioRoutingConfig) -> bool {
        self.open_settings(SettingsTab::Audio);
        self.reload_audio_routing_ui();
        let backend = routing
            .master
            .device
            .as_ref()
            .map_or(AudioBackend::Wasapi, crate::audio::devices::backend_of)
            .or_available(AudioBackend::compiled());
        let ui = &mut self.audio_routing_ui;
        ui.draft = routing;
        ui.set_backend(backend);
        let pending = ui.has_unapplied_edits();
        if pending {
            ui.notice = Some(TextKey::ConfigIoImportedAudioSetup.into());
        }
        pending
    }

    /// The settings to run now: `imported`, except that the outputs stay where they play and a
    /// playing deck keeps its input and DVS settings.
    fn hold_live_audio(&self, imported: &mut AppSettings) -> ImportedAudio {
        let wanted = imported.audio_routing.clone();
        let mut running = self.settings.audio_routing.clone();
        running.booth_gain_tenth_db = wanted.booth_gain_tenth_db;
        let busy: [bool; 2] = std::array::from_fn(|deck| self.engine.deck_in_use(deck));
        let mut held = [false; 2];
        for deck in 0..2 {
            let (old, new) = (&running.decks[deck], &wanted.decks[deck]);
            let changes = old.device != new.device
                || old.pair != new.pair
                || self.settings.dvs[deck].sanitized() != imported.dvs[deck].sanitized();
            if busy[deck] && changes {
                held[deck] = true;
                imported.dvs[deck] = self.settings.dvs[deck];
                // A held record still needs DVS on.
                imported.dvs_enabled |= imported.dvs[deck].mode != DvsMode::Int;
            } else {
                running.decks[deck] = new.clone();
            }
        }
        if busy == [false; 2] {
            running.mic = wanted.mic.clone();
        }
        let mut pending = wanted;
        for deck in 0..2 {
            // The mode follows the DVS settings, not the routing.
            pending.decks[deck].mode = running.decks[deck].mode;
        }
        let pending = (pending != running).then_some(pending);
        imported.audio_routing = running;
        imported.mirror_routing_to_legacy_fields();
        ImportedAudio { pending, held }
    }

    /// Applies loaded settings to the running app, as startup does, but leaves live audio alone
    /// and returns what still waits.
    fn adopt_settings(&mut self, mut settings: AppSettings) -> ImportedAudio {
        dvs::enforce_dvs_gate(&mut settings);
        let audio = self.hold_live_audio(&mut settings);
        self.close_dropdown();
        self.tooltip.dismiss();
        self.keybind_capture = None;
        self.keybind_conflict = None;
        self.keybind_reset_armed = false;
        self.settings = settings;

        let mixer = self.settings.deck_mixer.sanitized();
        self.params.apply_isolator_mode_with_overrides(
            self.settings.isolator_mode,
            mixer.custom_crossovers,
        );
        for id in ParamId::BAND_GAINS.into_iter().flatten() {
            self.midi_host.soft_takeover.reset_param(id);
        }
        self.params.set(
            ParamId::CROSSFADER_CURVE,
            mixer.crossfader_curve.to_choice() as f32,
        );
        self.params
            .set_bool(ParamId::CUE_SPLIT_MONO, mixer.split_mono_cue);
        self.params
            .set(ParamId::CROSSFADER_CUT_IN_PCT, mixer.crossfader_cut_in_pct);
        self.params
            .set(ParamId::VINYL_START_MS, f32::from(mixer.vinyl_start_ms));
        self.params
            .set(ParamId::VINYL_BRAKE_MS, f32::from(mixer.vinyl_brake_ms));
        self.wide_pitch = [mixer.default_pitch_range == preset::DefaultPitchRange::Pct12; 2];
        self.engine
            .set_booth_gain_db(self.settings.audio_routing.booth_gain_db());
        dvs::restore_inputs_except(&self.engine, &mut self.settings, audio.held);
        self.dvs_preview = [None; 2];

        self.master_side_mode = [MasterSideMode::for_console_mode(self.settings.console_mode); 2];
        self.sidebar_width = f32::from(self.settings.library_sidebar_width);
        self.queue_width = f32::from(self.settings.queue_panel_width);
        self.sync_single_deck_audio();
        self.waveform_mode = match self.settings.waveform_view {
            preset::WaveformView::Mono => slktr_ui::waveform::WaveformMode::Mono,
            preset::WaveformView::ThreeBand => slktr_ui::waveform::WaveformMode::Freq3Band,
        };
        self.waveform_style = match self.settings.waveform_shape {
            preset::WaveformShape::Bars => slktr_ui::waveform::WaveformStyle::Bars,
            preset::WaveformShape::Continuous => slktr_ui::waveform::WaveformStyle::Continuous,
        };

        self.midi_host.all_off();
        self.midi_host
            .out
            .set_enabled(self.settings.midi.feedback_enabled);
        if !cfg!(test) {
            self.midi
                .select_port(self.settings.midi.input_port.as_deref());
            self.midi_host
                .out
                .select_port(self.settings.midi.output_port.as_deref());
        }
        if let Some(name) = self.settings.midi.active_preset.clone() {
            self.midi_host.active_preset = name;
        }
        self.midi_host.feedback.invalidate();
        self.apply_learn_options();
        self.apply_layout_visibility();
        self.sync_audio_routing_ui();
        audio
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_core::audio::routing::ChannelPair;
    use slktr_core::recording::export::{Mp3Encoder, Mp3Program};

    #[test]
    fn a_user_skin_loads_by_id_and_a_broken_one_falls_back_to_matte() {
        let dir = std::env::temp_dir().join(format!("slktr-skin-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut skin: SkinFile = serde_json::from_str(slktr_ui::skin::builtin_skin_json(
            slktr_ui::theme::ThemeId::Roots,
        ))
        .unwrap();
        skin.id = "night".to_owned();
        skin.name = "Night".to_owned();
        skin.colors.bg = "#FFFFFF".to_owned();
        std::fs::write(
            dir.join("other-name.json"),
            serde_json::to_string(&skin).unwrap(),
        )
        .unwrap();

        let mut state = State::new();
        state.settings.skin_id = Some("night".to_owned());
        state.reload_active_palette_from(&dir);
        assert_eq!(state.active_skin_name, "Night");
        assert!(state.active_palette.bg.r > 0.99);

        std::fs::write(dir.join("night.json"), "{ not json").unwrap();
        std::fs::remove_file(dir.join("other-name.json")).unwrap();
        state.diagnostics_log.clear();
        state.reload_active_palette_from(&dir);
        assert_eq!(state.active_palette.bg, MATTE.bg);
        let entries = state.diagnostics_log.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].category, LogCategory::Skin);

        // A broken file is reported once, also when it is not the selected skin.
        state.diagnostics_log.clear();
        state.report_broken_skins(&dir);
        state.report_broken_skins(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(state.diagnostics_log.entries().len(), 1);
    }

    #[test]
    fn saved_settings_drive_layout_and_imported_outputs_wait_for_apply() {
        let mut state = State::new();
        state.settings.sampler_hidden = false;
        let layout = &mut state.settings.layout_config;
        layout.mirrored_decks = true;
        layout.show_library = false;
        layout.show_fx_rack = false;
        layout.show_mic = true;
        layout.show_sampler = false;
        state.apply_layout_visibility();
        assert!(!state.library_visible && !state.fx_visible && state.mic_visible);
        assert!(state.settings.sampler_hidden);

        state.toggle_fx_console();
        state.toggle_dj_library();
        let text = serde_json::to_string(&state.settings).unwrap();
        let saved: AppSettings = serde_json::from_str(&text).unwrap();
        assert!(saved.layout_config.mirrored_decks);
        assert!(saved.layout_config.show_fx_rack && saved.layout_config.show_library);
        assert!(!saved.layout_config.show_sampler);

        // A settings file from someone else cannot make SLKTR start a program.
        let own = std::env::temp_dir().join("own-lame");
        state.settings.mp3_encoder.lame = Some(own.clone());
        let mut foreign = state.settings.clone();
        foreign.mp3_encoder = Mp3Encoder {
            program: Mp3Program::Lame,
            lame: Some("other".into()),
            ffmpeg: Some("other".into()),
        };
        assert!(state.keep_own_mp3_programs(&mut foreign));
        assert_eq!(foreign.mp3_encoder.program, Mp3Program::Lame);
        assert_eq!(foreign.mp3_encoder.lame, Some(own));
        assert_eq!(foreign.mp3_encoder.ffmpeg, None);
        assert!(!state.keep_own_mp3_programs(&mut foreign));

        // An imported output must stay different from the running one until APPLY.
        let running = state.settings.audio_routing.master.clone();
        let mut imported = state.settings.clone();
        imported.audio_routing.master.pair = ChannelPair::new(2);
        let audio = state.adopt_settings(imported);
        assert_eq!(state.settings.audio_routing.master, running);
        assert!(state.stage_imported_routing(audio.pending.unwrap()));
        state.sync_audio_routing_ui();
        assert!(state.audio_routing_ui.has_unapplied_edits());
    }
}

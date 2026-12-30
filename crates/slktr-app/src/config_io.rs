//! The settings that `State` mirrors at runtime: the active skin palette, panel visibility and
//! MIDI learn options. Also portable `slktr-settings.json` export and import.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use rune::{FileDialogOptions, Tx};
use slktr_core::params::ParamId;
use slktr_core::portable::{
    ImportSummary, export_from_config_dir, import_into_config_dir, read_portable_file,
    write_portable_file,
};
use slktr_ui::skin::{SkinFile, load_skin_file};
use slktr_ui::theme::{MATTE, Palette};

use crate::diagnostics::LogCategory;
use crate::preset::{self, AppSettings, Theme, config_dir, normalize_skin_id};
use crate::{MasterSideMode, State, dvs};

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

/// The user skins that can be selected, one per id, by name. Broken files are left out.
pub(crate) fn scan_user_skins(dir: &Path) -> Vec<(SkinFile, Palette)> {
    let mut skins: Vec<(SkinFile, Palette)> = Vec::new();
    for path in skin_paths(dir) {
        let Ok((file, palette)) = load_skin_file(&path) else {
            continue;
        };
        if usable_skin_id(&file.id)
            && !skins
                .iter()
                .any(|(other, _)| other.id.eq_ignore_ascii_case(&file.id))
        {
            skins.push((file, palette));
        }
    }
    skins.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    skins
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

impl State {
    /// Saves the settings and reports a failure.
    pub(crate) fn save_settings(&mut self) {
        if let Err(error) = preset::save_settings(&self.settings) {
            self.status = format!("Could not save settings: {error}");
            self.diagnostics_log
                .error(LogCategory::Config, self.status.clone());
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
            format!("Could not load skin {wanted}; showing Matte. See Diagnostics.")
        } else {
            format!("Skin: {}.", self.active_skin_name)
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
            title: "Export SLKTR settings".into(),
            file_name: Some("slktr-settings.json".into()),
            filters: vec![("SLKTR settings".into(), vec!["json".into()])],
            ..Default::default()
        };
        tx.save_file(options, |state: &mut State, result, _| match result {
            Ok(Some(path)) => state.write_portable_settings(&path),
            Ok(None) => state.status = "Settings export cancelled.".into(),
            Err(error) => state.portable_failed(format!("Settings export error: {error}")),
        });
    }

    pub(crate) fn import_portable_settings(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Import SLKTR settings".into(),
            filters: vec![("SLKTR settings".into(), vec!["json".into()])],
            ..Default::default()
        };
        tx.open_file(options, |state: &mut State, result, _| match result {
            Ok(Some(path)) => state.read_portable_settings(&path),
            Ok(None) => state.status = "Settings import cancelled.".into(),
            Err(error) => state.portable_failed(format!("Settings import error: {error}")),
        });
    }

    fn portable_failed(&mut self, message: String) {
        self.diagnostics_log
            .error(LogCategory::Config, message.clone());
        self.status = message;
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
                self.status = "Settings exported.".into();
                self.diagnostics_log
                    .info(LogCategory::Config, self.status.clone());
            }
            Err(error) => self.portable_failed(format!("Could not export the settings: {error}")),
        }
    }

    fn read_portable_settings(&mut self, path: &Path) {
        let imported = read_portable_file(path)
            .and_then(|bundle| import_into_config_dir(&config_dir(), &bundle));
        match imported {
            Ok(summary) => self.reload_imported_files(&summary),
            Err(error) => self.portable_failed(format!("Could not import the settings: {error}")),
        }
    }

    /// Takes the imported files into memory, so that no later save writes the old values back.
    fn reload_imported_files(&mut self, summary: &ImportSummary) {
        let mut restart_audio = false;
        if summary.settings {
            match preset::load_settings() {
                Ok(Some(settings)) => restart_audio = self.adopt_settings(settings),
                Ok(None) => {}
                Err(error) => {
                    self.portable_failed(format!("Imported settings could not be read: {error}"));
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
        let mut status = format!(
            "Settings imported: {} MIDI preset(s), {} skin(s). Earlier files are in {}.",
            summary.midi_presets,
            summary.skins,
            summary.backup_dir.display()
        );
        if restart_audio {
            status.push_str(" Restart SLKTR to use the imported audio devices.");
        }
        self.diagnostics_log
            .info(LogCategory::Config, status.clone());
        self.status = status;
    }

    /// Applies loaded settings to the running app, as startup does. Audio outputs keep playing
    /// where they are; returns true when the new routing needs a restart.
    fn adopt_settings(&mut self, mut settings: AppSettings) -> bool {
        dvs::enforce_dvs_gate(&mut settings);
        let routing_changed = settings.audio_routing != self.settings.audio_routing;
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
        dvs::restore_inputs(&self.engine, &mut self.settings);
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
        routing_changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(state.active_palette.bg, MATTE.bg);
        let entries = state.diagnostics_log.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].category, LogCategory::Skin);
    }

    #[test]
    fn the_saved_layout_drives_visibility_and_keeps_mirrored_decks() {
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
    }
}

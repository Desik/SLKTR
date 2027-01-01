//! File-dialog actions shared by the header, footer and sampler.

use crate::State;
use rune::{FileDialogOptions, Tx};
use slktr_core::i18n::TextKey;
use slktr_core::i18n::reason;
use slktr_core::say;
use slktr_core::tooltips::Locale;

fn json_options(locale: Locale, title: TextKey, file_name: &str) -> FileDialogOptions {
    FileDialogOptions {
        title: title.text(locale).into(),
        file_name: Some(file_name.into()),
        filters: vec![("SLKTR JSON".into(), vec!["json".into()])],
        ..Default::default()
    }
}

pub(crate) fn new_preset(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogNewPreset, "new-preset.json");
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.create_new_preset_at(&path),
        Ok(None) => state.status = TextKey::SayNewPresetCancelled.into(),
        Err(error) => state.status = say!(TextKey::SayNewPresetError, reason(&error)),
    });
}

pub(crate) fn save_preset_as(state: &State, tx: &mut Tx) {
    let locale = state.settings.locale;
    let suggested = state.suggested_preset_filename();
    let options = json_options(locale, TextKey::DialogSavePreset, &suggested);
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.export_preset_to(&path),
        Ok(None) => state.status = TextKey::SayPresetSaveCancelled.into(),
        Err(error) => state.status = say!(TextKey::SayPresetSaveError, reason(&error)),
    });
}

pub(crate) fn import_preset(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogLoadPreset, "slktr-preset.json");
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.import_preset_from(&path),
        Ok(None) => state.status = TextKey::SayPresetLoadCancelled.into(),
        Err(error) => state.status = say!(TextKey::SayPresetLoadError, reason(&error)),
    });
}

pub(crate) fn export_mapping(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogExportMap, "slktr-mapping.json");
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.export_mapping_to(&path),
        Ok(None) => state.status = TextKey::SayMappingExportCancelled.into(),
        Err(error) => state.status = say!(TextKey::SayMappingExportError, reason(&error)),
    });
}

pub(crate) fn import_mapping(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogImportMap, "slktr-mapping.json");
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.import_mapping_from(&path),
        Ok(None) => state.status = TextKey::SayMappingImportCancelled.into(),
        Err(error) => state.status = say!(TextKey::SayMappingImportError, reason(&error)),
    });
}

pub(crate) fn choose_crate_folder(locale: Locale, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: TextKey::DialogAddFolder.text(locale).into(),
        ..Default::default()
    };
    tx.open_folder(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.add_crate_folder(path),
        Ok(None) => state.status = TextKey::SayFolderSelectionCancelled.into(),
        Err(error) => state.status = say!(TextKey::SayFolderDialogError, reason(&error)),
    });
}

/// Chooses the folder to search for missing tracks. The directory walk runs on a
/// `State` worker thread; this callback only forwards the selected folder.
pub(crate) fn relink_crate(locale: Locale, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: TextKey::DialogFindMissing.text(locale).into(),
        ..Default::default()
    };
    tx.open_folder(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.relink_missing(path),
        Ok(None) => state.status = TextKey::SayRelinkFolderSelectionCancelled.into(),
        Err(error) => state.status = say!(TextKey::SayRelinkFolderDialogError, reason(&error)),
    });
}

pub(crate) fn new_sample_kit(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogNewKit, "new-kit.json");
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.create_new_sample_kit_at(&path),
        Ok(None) => state.status = TextKey::SayNewSamplePresetCancelled.into(),
        Err(error) => state.status = say!(TextKey::SayNewSamplePresetError, reason(&error)),
    });
}

pub(crate) fn load_sample_kit(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogLoadKit, "sample-kit.json");
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.load_sample_kit_from(path),
        Ok(None) => state.status = TextKey::SaySamplePresetLoadCancelled.into(),
        Err(error) => state.status = say!(TextKey::SaySamplePresetLoadError, reason(&error)),
    });
}

pub(crate) fn save_sample_kit_as(state: &State, tx: &mut Tx) {
    let locale = state.settings.locale;
    let suggested = state.suggested_sample_kit_filename();
    let options = json_options(locale, TextKey::DialogSaveKit, &suggested);
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.save_sample_kit_to(&path),
        Ok(None) => state.status = TextKey::SaySamplePresetSaveCancelled.into(),
        Err(error) => state.status = say!(TextKey::SaySamplePresetSaveError, reason(&error)),
    });
}

pub(crate) fn choose_sample(tx: &mut Tx, slot: usize) {
    let options = FileDialogOptions::new()
        .filter(
            "Audio",
            &[
                "wav", "mp3", "flac", "m4a", "aac", "ogg", "opus", "aiff", "aif",
            ],
        )
        .filter_label("Audio");
    tx.open_file(options, move |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.load_sample_async(slot, path),
        Ok(None) => {
            state.status = say!(TextKey::SaySampleLoadCancelled, format!("{:02}", slot + 1))
        }
        Err(error) => state.status = say!(TextKey::SayFileDialogError, reason(&error)),
    });
}

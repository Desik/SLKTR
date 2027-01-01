//! File-dialog actions shared by the header, footer and sampler.

use crate::State;
use rune::{FileDialogOptions, Tx};
use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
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
        Ok(None) => state.status = TextKey::MessageNewPresetCancelled.into(),
        Err(error) => {
            state.status = say::MessageNewPresetError {
                error: reason(&error),
            }
            .say()
        }
    });
}

pub(crate) fn save_preset_as(state: &State, tx: &mut Tx) {
    let locale = state.settings.locale;
    let suggested = state.suggested_preset_filename();
    let options = json_options(locale, TextKey::DialogSavePreset, &suggested);
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.export_preset_to(&path),
        Ok(None) => state.status = TextKey::MessagePresetSaveCancelled.into(),
        Err(error) => {
            state.status = say::MessagePresetSaveError {
                error: reason(&error),
            }
            .say()
        }
    });
}

pub(crate) fn import_preset(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogLoadPreset, "slktr-preset.json");
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.import_preset_from(&path),
        Ok(None) => state.status = TextKey::MessagePresetLoadCancelled.into(),
        Err(error) => {
            state.status = say::MessagePresetLoadError {
                error: reason(&error),
            }
            .say()
        }
    });
}

pub(crate) fn export_mapping(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogExportMap, "slktr-mapping.json");
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.export_mapping_to(&path),
        Ok(None) => state.status = TextKey::MessageMappingExportCancelled.into(),
        Err(error) => {
            state.status = say::MessageMappingExportError {
                error: reason(&error),
            }
            .say()
        }
    });
}

pub(crate) fn import_mapping(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogImportMap, "slktr-mapping.json");
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.import_mapping_from(&path),
        Ok(None) => state.status = TextKey::MessageMappingImportCancelled.into(),
        Err(error) => {
            state.status = say::MessageMappingImportError {
                error: reason(&error),
            }
            .say()
        }
    });
}

pub(crate) fn choose_crate_folder(locale: Locale, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: TextKey::DialogAddFolder.text(locale).into(),
        ..Default::default()
    };
    tx.open_folder(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.add_crate_folder(path),
        Ok(None) => state.status = TextKey::MessageFolderSelectionCancelled.into(),
        Err(error) => {
            state.status = say::MessageFolderDialogError {
                error: reason(&error),
            }
            .say()
        }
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
        Ok(None) => state.status = TextKey::MessageRelinkFolderSelectionCancelled.into(),
        Err(error) => {
            state.status = say::MessageRelinkFolderDialogError {
                error: reason(&error),
            }
            .say()
        }
    });
}

pub(crate) fn new_sample_kit(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogNewKit, "new-kit.json");
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.create_new_sample_kit_at(&path),
        Ok(None) => state.status = TextKey::MessageNewSamplePresetCancelled.into(),
        Err(error) => {
            state.status = say::MessageNewSamplePresetError {
                error: reason(&error),
            }
            .say()
        }
    });
}

pub(crate) fn load_sample_kit(locale: Locale, tx: &mut Tx) {
    let options = json_options(locale, TextKey::DialogLoadKit, "sample-kit.json");
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.load_sample_kit_from(path),
        Ok(None) => state.status = TextKey::MessageSamplePresetLoadCancelled.into(),
        Err(error) => {
            state.status = say::MessageSamplePresetLoadError {
                error: reason(&error),
            }
            .say()
        }
    });
}

pub(crate) fn save_sample_kit_as(state: &State, tx: &mut Tx) {
    let locale = state.settings.locale;
    let suggested = state.suggested_sample_kit_filename();
    let options = json_options(locale, TextKey::DialogSaveKit, &suggested);
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.save_sample_kit_to(&path),
        Ok(None) => state.status = TextKey::MessageSamplePresetSaveCancelled.into(),
        Err(error) => {
            state.status = say::MessageSamplePresetSaveError {
                error: reason(&error),
            }
            .say()
        }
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
            state.status = say::MessageSampleLoadCancelled {
                slot: format!("{:02}", slot + 1),
            }
            .say()
        }
        Err(error) => {
            state.status = say::MessageFileDialogError {
                error: reason(&error),
            }
            .say()
        }
    });
}

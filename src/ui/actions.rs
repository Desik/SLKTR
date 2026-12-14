//! File-dialog actions shared by the header, footer and sampler.

use crate::State;
use rune::{FileDialogOptions, Tx};

fn json_options(title: &str, file_name: &str) -> FileDialogOptions {
    FileDialogOptions {
        title: title.into(),
        file_name: Some(file_name.into()),
        filters: vec![("SLKTR JSON".into(), vec!["json".into()])],
        ..Default::default()
    }
}

pub(crate) fn new_preset(tx: &mut Tx) {
    let options = json_options("New SLKTR preset", "new-preset.json");
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.create_new_preset_at(&path),
        Ok(None) => state.status = "New preset cancelled.".into(),
        Err(error) => state.status = format!("New preset error: {error}"),
    });
}

pub(crate) fn save_preset_as(state: &State, tx: &mut Tx) {
    let suggested = state.suggested_preset_filename();
    let options = json_options("Save SLKTR preset as", &suggested);
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.export_preset_to(&path),
        Ok(None) => state.status = "Preset save cancelled.".into(),
        Err(error) => state.status = format!("Preset save error: {error}"),
    });
}

pub(crate) fn import_preset(tx: &mut Tx) {
    let options = json_options("Load SLKTR preset", "slktr-preset.json");
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.import_preset_from(&path),
        Ok(None) => state.status = "Preset load cancelled.".into(),
        Err(error) => state.status = format!("Preset load error: {error}"),
    });
}

pub(crate) fn export_mapping(tx: &mut Tx) {
    let options = json_options("Export SLKTR MIDI map", "slktr-mapping.json");
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.export_mapping_to(&path),
        Ok(None) => state.status = "Mapping export cancelled.".into(),
        Err(error) => state.status = format!("Mapping export error: {error}"),
    });
}

pub(crate) fn import_mapping(tx: &mut Tx) {
    let options = json_options("Import SLKTR MIDI map", "slktr-mapping.json");
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.import_mapping_from(&path),
        Ok(None) => state.status = "Mapping import cancelled.".into(),
        Err(error) => state.status = format!("Mapping import error: {error}"),
    });
}

pub(crate) fn choose_crate_folder(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Add a folder to the crate".into(),
        ..Default::default()
    };
    tx.open_folder(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.add_crate_folder(path),
        Ok(None) => state.status = "Crate folder selection cancelled.".into(),
        Err(error) => state.status = format!("Folder dialog error: {error}"),
    });
}

pub(crate) fn choose_crate_files(tx: &mut Tx) {
    let options = FileDialogOptions::new()
        .filter(
            "Audio",
            &[
                "wav", "mp3", "flac", "m4a", "aac", "ogg", "opus", "aiff", "aif",
            ],
        )
        .filter_label("Audio");
    let options = FileDialogOptions {
        title: "Add files to the crate".into(),
        ..options
    };
    tx.open_files(options, |state: &mut State, result, _| match result {
        Ok(Some(paths)) => state.add_crate_files(paths),
        Ok(None) => state.status = "Crate file selection cancelled.".into(),
        Err(error) => state.status = format!("File dialog error: {error}"),
    });
}

/// Chooses a search folder for missing virtual-track relinking. The directory walk runs on a
/// `State` worker thread; this callback only forwards the selected folder.
pub(crate) fn relink_crate(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Relink missing virtual tracks".into(),
        ..Default::default()
    };
    tx.open_folder(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.relink_active_crate_missing(path),
        Ok(None) => state.status = "Relink folder selection cancelled.".into(),
        Err(error) => state.status = format!("Relink folder dialog error: {error}"),
    });
}

/// Imports an external library file. The parser runs on a `State` worker thread; this callback
/// only forwards the selected path.
pub(crate) fn import_crate(tx: &mut Tx) {
    let options = FileDialogOptions::new()
        .filter("Crate files", &["xml", "crate", "m3u", "m3u8"])
        .filter_label("Crate files");
    let options = FileDialogOptions {
        title: "Import Rekordbox XML, Serato crate or M3U".into(),
        ..options
    };
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.import_crate_file(path),
        Ok(None) => state.status = "Crate import cancelled.".into(),
        Err(error) => state.status = format!("Crate import dialog error: {error}"),
    });
}

pub(crate) fn choose_deck_track(tx: &mut Tx, deck: usize) {
    let options = FileDialogOptions::new()
        .filter(
            "Audio",
            &[
                "wav", "mp3", "flac", "m4a", "aac", "ogg", "opus", "aiff", "aif",
            ],
        )
        .filter_label("Audio");
    let title = if deck == 0 {
        "Load a track on Deck A"
    } else {
        "Load a track on Deck B"
    };
    let options = FileDialogOptions {
        title: title.into(),
        ..options
    };
    tx.open_file(options, move |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.load_external_track_to(deck, path),
        Ok(None) => state.status = "Load cancelled.".into(),
        Err(error) => state.status = format!("File dialog error: {error}"),
    });
}

pub(crate) fn new_sample_kit(tx: &mut Tx) {
    let options = json_options("New SLKTR sample preset", "new-kit.json");
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.create_new_sample_kit_at(&path),
        Ok(None) => state.status = "New sample preset cancelled.".into(),
        Err(error) => state.status = format!("New sample preset error: {error}"),
    });
}

pub(crate) fn load_sample_kit(tx: &mut Tx) {
    let options = json_options("Load SLKTR sample preset", "sample-kit.json");
    tx.open_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.load_sample_kit_from(path),
        Ok(None) => state.status = "Sample preset load cancelled.".into(),
        Err(error) => state.status = format!("Sample preset load error: {error}"),
    });
}

pub(crate) fn save_sample_kit_as(state: &State, tx: &mut Tx) {
    let suggested = state.suggested_sample_kit_filename();
    let options = json_options("Save SLKTR sample preset as", &suggested);
    tx.save_file(options, |state: &mut State, result, _| match result {
        Ok(Some(path)) => state.save_sample_kit_to(&path),
        Ok(None) => state.status = "Sample preset save cancelled.".into(),
        Err(error) => state.status = format!("Sample preset save error: {error}"),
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
        Ok(None) => state.status = format!("Sample {:02} load cancelled.", slot + 1),
        Err(error) => state.status = format!("File dialog error: {error}"),
    });
}

//! REC, SAVE and ×: what the user sees of the recorder in `audio::engine`.

pub(crate) mod export;
pub(crate) mod local_time;

use crate::audio::engine::{
    RecorderEvent, RecordingOptions, RecordingProgress, StopReason, StoppedTake, minutes_left,
};
use crate::{PendingModal, RecordingUi, State};
use slktr_core::i18n::{Text, TextKey, say};
use slktr_core::recording::tracklist::TrackName;
use slktr_core::tooltips::Locale;
use std::time::{Duration, Instant};

/// Warn when this many minutes of space are left, once each.
const SPACE_WARNINGS: [u64; 3] = [10, 5, 1];
/// How often the Recording page looks at the drive while nothing records.
const SPACE_INTERVAL: Duration = Duration::from_secs(5);

/// What the screen shows about the running or waiting take.
#[derive(Default)]
pub(crate) struct RecordingView {
    pub progress: RecordingProgress,
    /// Length of the take that waits.
    pub waiting_seconds: f64,
    pub waiting_bytes: u64,
    reported_gaps: u32,
    reported_minutes: Option<u64>,
    reported_own_folder: bool,
    space_checked: Option<Instant>,
    /// The load on each deck whose name the recorder has.
    named_loads: [Option<u64>; 2],
}

/// The recorder in numbers, for the command line and MCP.
pub(crate) struct RecordSummary {
    pub seconds: f64,
    pub bytes: u64,
    pub multitrack: bool,
    pub tracks: u32,
    pub markers: u32,
    pub lost_seconds: f64,
    pub free_bytes: Option<u64>,
    pub minutes_left: Option<u64>,
}

/// `m:ss`, or `h:mm:ss` from one hour.
pub(crate) fn clock(seconds: usize) -> String {
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A size in the largest unit that keeps it readable. Decimal, as drives are sold.
pub(crate) fn file_size(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1.0e6;
    if megabytes < 1_000.0 {
        format!("{megabytes:.0} MB")
    } else if megabytes < 100_000.0 {
        format!("{:.1} GB", megabytes / 1_000.0)
    } else {
        format!("{:.0} GB", megabytes / 1_000.0)
    }
}

/// Recording time in words, for "about 3 hours".
pub(crate) fn rough_time(locale: Locale, minutes: u64) -> String {
    if minutes < 120 {
        say::TimeMinutes { count: minutes }.with(locale)
    } else {
        say::TimeHours {
            count: minutes / 60,
        }
        .with(locale)
    }
}

/// The warning that `minutes` calls for.
fn space_warning(minutes: u64) -> Option<u64> {
    SPACE_WARNINGS.into_iter().rfind(|limit| minutes <= *limit)
}

/// True when the space left must stand out on the screen.
pub(crate) fn space_is_low(minutes: u64) -> bool {
    space_warning(minutes).is_some()
}

/// "Space left" on the Recording page, and whether it is low.
pub(crate) fn space_left(locale: Locale, free_bytes: u64, bytes_per_second: u64) -> (String, bool) {
    let minutes = minutes_left(free_bytes, bytes_per_second).unwrap_or(0);
    let time = if minutes == 0 {
        TextKey::RecordingUnderMinute.text(locale).to_owned()
    } else {
        let time = rough_time(locale, minutes);
        match minutes {
            1 => say::RecordingAboutOne { time }.with(locale),
            2..=119 => say::RecordingAboutMinutes { time }.with(locale),
            _ => say::RecordingAboutTime { time }.with(locale),
        }
    };
    let text = format!("{}, {time}", file_size(free_bytes));
    (text, space_is_low(minutes))
}

pub(crate) fn space_message(minutes: u64) -> Text {
    if minutes == 0 {
        TextKey::RecordingDriveFullSoon.into()
    } else {
        say::RecordingDriveLow {
            minutes: Text::each(|locale| rough_time(locale, minutes)),
        }
        .say()
    }
}

pub(crate) fn stop_message(stopped: &StoppedTake) -> Text {
    let length = clock(stopped.seconds as usize);
    let cause = match (&stopped.error, stopped.reason) {
        (Some(error), StopReason::User) => sentence(error).into(),
        (Some(error), _) => say::RecordingStoppedBecause {
            error: sentence(error),
        }
        .say(),
        (None, StopReason::RateChanged) => TextKey::RecordingRateChanged.into(),
        (None, StopReason::TooSlow) => TextKey::RecordingDriveSlow.into(),
        (None, StopReason::DiskFull) => TextKey::RecordingDriveFull.into(),
        (None, _) => Text::default(),
    };
    if stopped.id.is_none() {
        return if cause.is_empty() {
            TextKey::RecordingStoppedEmpty.into()
        } else {
            say::RecordingNothingCaptured { cause }.say()
        };
    }
    let mut message = if cause.is_empty() {
        say::RecordingStoppedTime { length }.say()
    } else {
        say::RecordingKeptTime { cause, length }.say()
    };
    if stopped.lost_seconds > 0.0 {
        message.push(
            say::RecordingGap {
                seconds: format!("{:.1}", stopped.lost_seconds.max(0.1)),
            }
            .say(),
        );
    }
    message.push(" ");
    message.push(TextKey::RecordingSaveOrDelete);
    message
}

/// Offers a take from an earlier run. `more` takes follow it.
pub(crate) fn waiting_message(seconds: f64, more: usize) -> Text {
    let more = if more == 0 {
        Text::default()
    } else {
        say::RecordingMoreWaiting { count: more }.say()
    };
    say::RecordingWaiting {
        length: clock(seconds as usize),
        more,
    }
    .say()
}

/// Starts with a capital and ends with a full stop.
fn sentence(error: &str) -> String {
    let error = error.trim().trim_end_matches('.');
    let mut chars = error.chars();
    chars.next().map_or_else(String::new, |first| {
        format!("{}{}.", first.to_uppercase(), chars.as_str())
    })
}

impl State {
    pub fn toggle_recording(&mut self) {
        match self.recording {
            RecordingUi::Idle => {
                if let Err(error) = self.record_start() {
                    self.status = say::RecordingStartError { error: &error }.say();
                }
            }
            RecordingUi::Capturing(_) => {
                let _ = self.record_stop();
            }
            // A waiting take is never recorded over: REC and M save it first.
            RecordingUi::Pending(id) => self.save_take(id),
            // A key or a controller must not put a window over a running mix.
            RecordingUi::Exporting(_) => {
                self.status = TextKey::RecordingBusyExporting.into();
            }
            RecordingUi::Finishing => {}
        }
    }

    /// Starts a take, unless one runs or waits. Nothing is ever recorded over.
    pub(crate) fn record_start(&mut self) -> Result<(), String> {
        match self.recording {
            RecordingUi::Idle => {}
            RecordingUi::Capturing(_) => return Err("A recording is already running.".into()),
            RecordingUi::Finishing => {
                return Err("SLKTR is still finishing the last recording.".into());
            }
            RecordingUi::Exporting(_) => {
                return Err("SLKTR is still exporting the last recording.".into());
            }
            RecordingUi::Pending(_) => {
                return Err(
                    "The last recording is waiting in SLKTR. Export it or delete it there first."
                        .into(),
                );
            }
        }
        self.engine.start_recording(RecordingOptions {
            folder: self.settings.recording_folder.clone(),
            multitrack: self.settings.record_multitrack,
            track_seconds: self.settings.record_track_seconds.clamp(1, 60),
        })?;
        local_time::refresh();
        self.recording_view = RecordingView::default();
        self.name_recorded_decks();
        self.recording = RecordingUi::Capturing(0);
        self.status = TextKey::RecordingStarted.into();
        Ok(())
    }

    pub(crate) fn record_stop(&mut self) -> Result<(), String> {
        let RecordingUi::Capturing(_) = self.recording else {
            return Err("No recording is running.".into());
        };
        self.engine.stop_recording();
        self.recording = RecordingUi::Finishing;
        Ok(())
    }

    /// Marks this moment. Returns the marker's number and its time in seconds.
    pub(crate) fn record_marker(&mut self, title: String) -> Result<(u32, f64), String> {
        let (number, seconds) = self
            .engine
            .mark_recording(title)
            .map_err(|error| sentence(&error))?;
        self.status = say::RecordingMarkerStatus {
            number,
            time: clock(seconds as usize),
        }
        .say();
        Ok((u32::try_from(number).unwrap_or(u32::MAX), seconds))
    }

    /// The marker button and key.
    pub(crate) fn add_recording_marker(&mut self) {
        if let Err(error) = self.record_marker(String::new()) {
            self.status = Text::from(error);
        }
    }

    pub(crate) fn record_summary(&self) -> RecordSummary {
        let view = &self.recording_view;
        let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        if let Some(progress) = self.engine.recording_progress() {
            return RecordSummary {
                seconds: progress.seconds,
                bytes: (progress.seconds * progress.bytes_per_second as f64) as u64,
                multitrack: progress.multitrack,
                tracks: count(progress.tracks),
                markers: count(progress.markers),
                lost_seconds: progress.lost_seconds,
                free_bytes: progress.free_bytes,
                minutes_left: progress.minutes_left(),
            };
        }
        let waiting = self.recording != RecordingUi::Idle;
        RecordSummary {
            seconds: if waiting { view.waiting_seconds } else { 0.0 },
            bytes: if waiting { view.waiting_bytes } else { 0 },
            multitrack: if waiting {
                view.progress.multitrack
            } else {
                self.settings.record_multitrack
            },
            tracks: if waiting {
                count(view.progress.tracks)
            } else {
                0
            },
            markers: if waiting {
                count(view.progress.markers)
            } else {
                0
            },
            lost_seconds: if waiting {
                view.progress.lost_seconds
            } else {
                0.0
            },
            free_bytes: view.progress.free_bytes,
            minutes_left: None,
        }
    }

    /// Tells the recorder what is on the decks. A name goes with the load it was read for.
    fn name_recorded_decks(&mut self) {
        for deck in 0..2 {
            let load = self.deck_generations[deck];
            if self.recording_view.named_loads[deck] == Some(load) {
                continue;
            }
            self.recording_view.named_loads[deck] = Some(load);
            let title = self.deck_names[deck].clone();
            let id = self.deck_track_paths[deck]
                .as_deref()
                .map_or_else(|| title.clone(), slktr_core::track_meta::path_cache_key);
            let artist = self.deck_artists[deck].clone();
            self.engine
                .name_recorded_deck(deck, load, TrackName { id, title, artist });
        }
    }

    /// × asks first: a take can be hours long.
    pub(crate) fn ask_discard_take(&mut self, id: u64) {
        match self.recording {
            RecordingUi::Pending(now) if now == id => {
                self.ask(PendingModal::DiscardRecording(id));
            }
            RecordingUi::Exporting(_) => {
                self.status = TextKey::RecordingCancelExportFirst.into();
            }
            _ => {}
        }
    }

    pub(crate) fn resolve_discard_take(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| matches!(ask, PendingModal::DiscardRecording(_)));
        let Some(PendingModal::DiscardRecording(id)) = asked else {
            return;
        };
        if confirmed && self.recording == RecordingUi::Pending(id) {
            match self.engine.discard_recording(id) {
                Ok(()) => {
                    self.forget_take();
                    self.status = TextKey::RecordingDeleted.into();
                }
                Err(error) => self.discard_failed(&error),
            }
        }
    }

    /// Shows a take that waits, whether it just stopped or comes from an earlier run.
    fn show_waiting(&mut self, id: u64, seconds: f64, bytes: u64) {
        self.recording = RecordingUi::Pending(id);
        self.take_export = None;
        let view = &mut self.recording_view;
        view.waiting_seconds = seconds;
        view.waiting_bytes = bytes;
        if let Some(waiting) = self.engine.waiting_recording(id) {
            let source = waiting.source;
            view.progress.multitrack = source.format.channels > 2;
            view.progress.tracks = source.log.tracks.len();
            view.progress.markers = source.log.markers.len();
        }
    }

    /// Follows the recorder. Returns true when the screen must change.
    pub(crate) fn poll_recording(&mut self) -> bool {
        let mut changed = false;
        if matches!(self.recording, RecordingUi::Capturing(_)) {
            self.name_recorded_decks();
        }
        if let RecordingUi::Capturing(shown) = self.recording
            && let Some(progress) = self.engine.recording_progress()
        {
            let seconds = progress.seconds as usize;
            let before = &self.recording_view.progress;
            let space_changed = progress.free_bytes.is_some() != before.free_bytes.is_some()
                || progress.markers != before.markers;
            self.recording_view.progress = progress;
            if seconds != shown || space_changed {
                self.recording = RecordingUi::Capturing(seconds);
                changed = true;
            }
            changed |= self.report_recording_trouble();
        }
        if matches!(self.recording, RecordingUi::Exporting(_)) {
            changed |= self.poll_export();
        }
        if let Some(event) = self.engine.poll_recorder() {
            self.on_recorder_event(event);
            changed = true;
        }
        if self.recording == RecordingUi::Idle
            && let Some(take) = self.engine.next_recovered_recording()
        {
            local_time::refresh();
            self.show_waiting(take.id, take.seconds, take.bytes);
            // Keeps "Original recording deleted." or "Recording deleted." in view when the next take follows it.
            let mut message = Text::default();
            if self.recovered_offered {
                message.push(&self.status);
                message.push(" ");
            }
            self.recovered_offered = true;
            message.push(waiting_message(take.seconds, take.waiting));
            self.status = message;
            changed = true;
        }
        changed
    }

    fn on_recorder_event(&mut self, event: RecorderEvent) {
        match event {
            RecorderEvent::Stopped(stopped) => {
                match stopped.id {
                    Some(id) => self.show_waiting(id, stopped.seconds, stopped.bytes),
                    None => self.recording = RecordingUi::Idle,
                }
                self.status = stop_message(&stopped);
            }
            RecorderEvent::DriveNotAnswering => {
                self.status = TextKey::RecordingDriveUnresponsive.into();
            }
            RecorderEvent::Exported(result) => self.export_finished(result),
        }
    }

    /// Lost audio and low space must never pass in silence.
    fn report_recording_trouble(&mut self) -> bool {
        let view = &mut self.recording_view;
        let progress = &view.progress;
        if progress.gaps > view.reported_gaps {
            view.reported_gaps = progress.gaps;
            self.status = say::RecordingGapWarning {
                seconds: format!("{:.1}", progress.lost_seconds.max(0.1)),
            }
            .say();
            return true;
        }
        if progress.own_folder && !view.reported_own_folder {
            view.reported_own_folder = true;
            self.status = TextKey::RecordingFallbackFolder.into();
            return true;
        }
        if let Some(minutes) = progress.minutes_left()
            && let Some(limit) = space_warning(minutes)
            && view.reported_minutes.is_none_or(|last| limit < last)
        {
            view.reported_minutes = Some(limit);
            self.status = space_message(minutes);
            return true;
        }
        false
    }

    /// Keeps the free space on the Recording page and in the export window fresh while nothing
    /// records.
    pub(crate) fn poll_recording_space(&mut self) -> bool {
        if matches!(self.recording, RecordingUi::Capturing(_)) {
            return false;
        }
        let exporting = self.export_window_open();
        let view = &mut self.recording_view;
        if view
            .space_checked
            .is_none_or(|at| at.elapsed() >= SPACE_INTERVAL)
        {
            view.space_checked = Some(Instant::now());
            let folder = match &self.take_export {
                Some(take) if exporting => Some(take.folder.clone()),
                _ => self.settings.recording_folder.clone(),
            };
            self.engine.check_recording_space(folder);
        }
        let free = self.engine.recording_space();
        let changed = free != view.progress.free_bytes;
        if changed {
            view.progress.free_bytes = free;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_take_says_why_and_what_is_kept() {
        let stopped = |id, reason, error: Option<&str>, lost_seconds| StoppedTake {
            id,
            seconds: 3_725.0,
            bytes: 1,
            lost_seconds,
            reason,
            error: error.map(str::to_owned),
        };
        let user = stop_message(&stopped(Some(1), StopReason::User, None, 0.0));
        assert!(user.en().starts_with("Recording stopped (1:02:05)."));
        for (reason, word) in [
            (StopReason::RateChanged, "sample rate"),
            (StopReason::TooSlow, "too slow"),
            (StopReason::DiskFull, "almost full"),
        ] {
            let text = stop_message(&stopped(Some(1), reason, None, 0.0));
            assert!(
                text.en().contains(word) && text.en().contains("kept 1:02:05"),
                "{text:?}"
            );
        }
        let failed = stopped(
            Some(1),
            StopReason::WriteFailed,
            Some("the drive is full"),
            2.0,
        );
        let text = stop_message(&failed);
        assert!(
            text.en().contains("The drive is full.") && text.en().contains("2.0 s are missing")
        );
        let nothing = stop_message(&stopped(None, StopReason::User, None, 0.0));
        assert!(nothing.en().contains("no audio"));
    }

    #[test]
    fn the_recording_page_and_the_bar_agree_on_the_time_left() {
        let stereo = 384_000;
        for free_bytes in [
            0,
            90_000_000,
            110_000_000,
            208_000_000,
            335_000_000,
            400_000_000,
        ] {
            for bytes_per_second in [stereo, stereo * 3] {
                let progress = RecordingProgress {
                    free_bytes: Some(free_bytes),
                    bytes_per_second,
                    ..Default::default()
                };
                let bar = progress.minutes_left().unwrap();
                let (page, low) = space_left(Locale::En, free_bytes, bytes_per_second);
                let time = if bar == 0 {
                    "less than a minute".to_owned()
                } else {
                    format!("about {}", rough_time(Locale::En, bar))
                };
                assert!(page.ends_with(&time), "{page}: the bar says {bar}");
                assert_eq!(low, bar <= 10);
                // The promised time fits above the 100 MB at which SLKTR stops.
                let promised = bar * 60 * bytes_per_second;
                assert!(bar == 0 || promised + 100_000_000 <= free_bytes);
            }
        }
        assert_eq!(
            space_left(Locale::En, 208_000_000, stereo),
            ("208 MB, about 4 minutes".to_owned(), true)
        );
    }

    #[test]
    fn spanish_recording_status_uses_the_current_duration_and_space() {
        assert_eq!(
            space_left(Locale::Es, 208_000_000, 384_000),
            ("208 MB, unos 4 minutos".to_owned(), true)
        );
        assert_eq!(
            waiting_message(3_725.0, 2).get(Locale::Es),
            "Hay una grabación sin guardar (1:02:05). Pulsa GUARDAR para conservarla o × para borrarla. Quedan 2 después de esta."
        );
    }

    #[test]
    fn low_space_warns_once_for_each_limit() {
        assert_eq!(
            [200, 11, 10, 6, 5, 2, 1, 0].map(space_warning),
            [
                None,
                None,
                Some(10),
                Some(10),
                Some(5),
                Some(5),
                Some(1),
                Some(1)
            ]
        );
    }
}

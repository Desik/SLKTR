//! REC, SAVE and ×: what the user sees of the recorder in `audio::engine`.

use crate::audio::engine::{
    RecorderEvent, RecordingOptions, RecordingProgress, StopReason, StoppedTake, minutes_left,
};
use crate::{PendingModal, RecordingUi, State};
use rune::{FileDialogOptions, Tx};
use std::time::{Duration, Instant};

/// Warn when this many minutes of space are left, once each.
const SPACE_WARNINGS: [u64; 3] = [10, 5, 1];
/// How often the Recording page looks at the drive while nothing records.
const SPACE_INTERVAL: Duration = Duration::from_secs(5);

/// What the screen shows about the running or waiting take.
#[derive(Default)]
pub(crate) struct RecordingView {
    pub progress: RecordingProgress,
    /// Length of the take that waits for SAVE.
    pub waiting_seconds: f64,
    pub waiting_bytes: u64,
    reported_gaps: u32,
    reported_minutes: Option<u64>,
    reported_own_folder: bool,
    space_checked: Option<Instant>,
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

fn plural(count: u64, unit: &str) -> String {
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// Recording time in words, for "about 3 hours".
pub(crate) fn rough_time(minutes: u64) -> String {
    if minutes < 120 {
        plural(minutes, "minute")
    } else {
        plural(minutes / 60, "hour")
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
pub(crate) fn space_left(free_bytes: u64, bytes_per_second: u64) -> (String, bool) {
    let minutes = minutes_left(free_bytes, bytes_per_second).unwrap_or(0);
    let time = if minutes == 0 {
        "less than a minute".to_owned()
    } else {
        format!("about {}", rough_time(minutes))
    };
    let text = format!("{}, {time}", file_size(free_bytes));
    (text, space_is_low(minutes))
}

pub(crate) fn space_message(minutes: u64) -> String {
    if minutes == 0 {
        "The drive is almost full. The recording will stop in less than a minute.".into()
    } else {
        format!(
            "The drive is almost full. It has room for about {} of recording.",
            rough_time(minutes)
        )
    }
}

pub(crate) fn stop_message(stopped: &StoppedTake) -> String {
    let length = clock(stopped.seconds as usize);
    let cause = match (&stopped.error, stopped.reason) {
        (Some(error), StopReason::User) => format!("{} ", sentence(error)),
        (Some(error), _) => format!("The recording stopped. {} ", sentence(error)),
        (None, StopReason::RateChanged) => {
            "The recording stopped because the sample rate changed. ".into()
        }
        (None, StopReason::TooSlow) => {
            "The recording stopped because the drive is too slow. ".into()
        }
        (None, StopReason::DiskFull) => {
            "The recording stopped because the drive is almost full. ".into()
        }
        (None, _) => String::new(),
    };
    if stopped.id.is_none() {
        return if cause.is_empty() {
            "Recording stopped: no audio was captured.".into()
        } else {
            format!("{cause}No audio was captured.")
        };
    }
    let lost = if stopped.lost_seconds > 0.0 {
        format!(
            " {:.1} s are missing and left silent.",
            stopped.lost_seconds.max(0.1)
        )
    } else {
        String::new()
    };
    let kept = if cause.is_empty() {
        format!("Recording stopped ({length}).")
    } else {
        format!("{cause}SLKTR kept {length}.")
    };
    format!("{kept}{lost} SAVE it, or × to delete it.")
}

/// Offers a take from an earlier run. `more` takes follow it.
pub(crate) fn waiting_message(seconds: f64, more: usize) -> String {
    let more = match more {
        0 => String::new(),
        more => format!(" {more} more after this one."),
    };
    format!(
        "An unsaved recording ({}) is waiting. SAVE it, or × to delete it.{more}",
        clock(seconds as usize)
    )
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
    pub fn toggle_recording(&mut self, tx: &mut Tx) {
        match self.recording {
            RecordingUi::Idle => self.start_recording(),
            RecordingUi::Capturing(_) => {
                self.engine.stop_recording();
                self.recording = RecordingUi::Finishing;
            }
            // A waiting take is never recorded over: REC and M save it first.
            RecordingUi::Pending(id) => self.save_take(id, tx),
            RecordingUi::Finishing | RecordingUi::ChoosingPath(_) | RecordingUi::Writing(_) => {}
        }
    }

    fn start_recording(&mut self) {
        let options = RecordingOptions {
            folder: self.settings.recording_folder.clone(),
            multitrack: self.settings.record_multitrack,
        };
        match self.engine.start_recording(options) {
            Ok(()) => {
                self.recording_view = RecordingView::default();
                self.recording = RecordingUi::Capturing(0);
                self.status = "Recording the master bus to WAV…".into();
            }
            Err(error) => self.status = format!("Could not start recording: {error}"),
        }
    }

    /// × asks first: a take can be hours long.
    pub(crate) fn ask_discard_take(&mut self, id: u64) {
        if self.recording == RecordingUi::Pending(id) {
            self.ask(PendingModal::DiscardRecording(id));
        }
    }

    pub(crate) fn resolve_discard_take(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| matches!(ask, PendingModal::DiscardRecording(_)));
        let Some(PendingModal::DiscardRecording(id)) = asked else {
            return;
        };
        if confirmed
            && self.recording == RecordingUi::Pending(id)
            && self.engine.discard_recording(id)
        {
            self.recording = RecordingUi::Idle;
            self.status = "Recording deleted.".into();
        }
    }

    fn save_take(&mut self, id: u64, tx: &mut Tx) {
        self.recording = RecordingUi::ChoosingPath(id);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        let options = FileDialogOptions {
            title: "Save dub recording".into(),
            directory: self.settings.recording_folder.clone(),
            file_name: Some(format!("slktr-{stamp}.wav")),
            filters: vec![("WAV audio".into(), vec!["wav".into()])],
            ..Default::default()
        };
        tx.save_file(options, move |state: &mut State, result, _| {
            if state.recording != RecordingUi::ChoosingPath(id) {
                return;
            }
            let outcome = match result {
                Ok(Some(path)) => state.engine.write_recording(id, path),
                Ok(None) => Err("Save cancelled".into()),
                Err(error) => Err(format!("Save dialog error: {error}")),
            };
            match outcome {
                Ok(()) => {
                    state.recording = RecordingUi::Writing(id);
                    state.status = "Saving recording…".into();
                }
                Err(error) => {
                    state.recording = RecordingUi::Pending(id);
                    state.status = format!("{error}. Recording retained; press SAVE to retry.");
                }
            }
        });
    }

    /// Follows the recorder. Returns true when the screen must change.
    pub(crate) fn poll_recording(&mut self) -> bool {
        let mut changed = false;
        if let RecordingUi::Capturing(shown) = self.recording
            && let Some(progress) = self.engine.recording_progress()
        {
            let seconds = progress.seconds as usize;
            let space_changed =
                progress.free_bytes.is_some() != self.recording_view.progress.free_bytes.is_some();
            self.recording_view.progress = progress;
            if seconds != shown || space_changed {
                self.recording = RecordingUi::Capturing(seconds);
                changed = true;
            }
            changed |= self.report_recording_trouble();
        }
        if let Some(event) = self.engine.poll_recorder() {
            self.on_recorder_event(event);
            changed = true;
        }
        if self.recording == RecordingUi::Idle
            && let Some(take) = self.engine.next_recovered_recording()
        {
            self.recording_view.waiting_seconds = take.seconds;
            self.recording_view.waiting_bytes = take.bytes;
            self.recording = RecordingUi::Pending(take.id);
            // Keeps "Saved …" or "Recording deleted." in view when the next take follows it.
            let before = if self.recovered_offered {
                format!("{} ", self.status)
            } else {
                String::new()
            };
            self.recovered_offered = true;
            self.status = format!("{before}{}", waiting_message(take.seconds, take.waiting));
            changed = true;
        }
        changed
    }

    fn on_recorder_event(&mut self, event: RecorderEvent) {
        match event {
            RecorderEvent::Stopped(stopped) => {
                self.recording = stopped.id.map_or(RecordingUi::Idle, RecordingUi::Pending);
                self.recording_view.waiting_seconds = stopped.seconds;
                self.recording_view.waiting_bytes = stopped.bytes;
                self.status = stop_message(&stopped);
            }
            RecorderEvent::DriveNotAnswering => {
                self.status = "The drive does not answer. SLKTR keeps trying to finish the \
                    recording. Do not unplug the drive."
                    .into();
            }
            RecorderEvent::Saved(Ok(path)) => {
                self.recording = RecordingUi::Idle;
                self.status = format!("Saved {}", path.display());
            }
            RecorderEvent::Saved(Err(error)) => {
                if let RecordingUi::Writing(id) = self.recording {
                    self.recording = RecordingUi::Pending(id);
                }
                self.status = format!(
                    "Could not save recording. {} Press SAVE to retry.",
                    sentence(&error)
                );
            }
        }
    }

    /// Lost audio and low space must never pass in silence.
    fn report_recording_trouble(&mut self) -> bool {
        let view = &mut self.recording_view;
        let progress = &view.progress;
        if progress.gaps > view.reported_gaps {
            view.reported_gaps = progress.gaps;
            self.status = format!(
                "The drive is too slow for the recording. {:.1} s are missing so far.",
                progress.lost_seconds.max(0.1)
            );
            return true;
        }
        if progress.own_folder && !view.reported_own_folder {
            view.reported_own_folder = true;
            self.status = "Your recording folder does not work, so SLKTR records to its own \
                folder. SAVE still asks you where to put the file."
                .into();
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

    /// Keeps "Space left" on the Recording page fresh while nothing records.
    pub(crate) fn poll_recording_space(&mut self) -> bool {
        if matches!(self.recording, RecordingUi::Capturing(_)) {
            return false;
        }
        let view = &mut self.recording_view;
        if view
            .space_checked
            .is_none_or(|at| at.elapsed() >= SPACE_INTERVAL)
        {
            view.space_checked = Some(Instant::now());
            self.engine
                .check_recording_space(self.settings.recording_folder.clone());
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
        assert!(user.starts_with("Recording stopped (1:02:05)."));
        for (reason, word) in [
            (StopReason::RateChanged, "sample rate"),
            (StopReason::TooSlow, "too slow"),
            (StopReason::DiskFull, "almost full"),
        ] {
            let text = stop_message(&stopped(Some(1), reason, None, 0.0));
            assert!(
                text.contains(word) && text.contains("kept 1:02:05"),
                "{text}"
            );
        }
        let failed = stopped(
            Some(1),
            StopReason::WriteFailed,
            Some("the drive is full"),
            2.0,
        );
        let text = stop_message(&failed);
        assert!(text.contains("The drive is full.") && text.contains("2.0 s are missing"));
        let nothing = stop_message(&stopped(None, StopReason::User, None, 0.0));
        assert!(nothing.contains("no audio"));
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
                let (page, low) = space_left(free_bytes, bytes_per_second);
                let time = if bar == 0 {
                    "less than a minute".to_owned()
                } else {
                    format!("about {}", rough_time(bar))
                };
                assert!(page.ends_with(&time), "{page}: the bar says {bar}");
                assert_eq!(low, bar <= 10);
                // The promised time fits above the 100 MB at which SLKTR stops.
                let promised = bar * 60 * bytes_per_second;
                assert!(bar == 0 || promised + 100_000_000 <= free_bytes);
            }
        }
        assert_eq!(
            space_left(208_000_000, stereo),
            ("208 MB, about 4 minutes".to_owned(), true)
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

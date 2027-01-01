//! What played during a take: the tracks that the audience heard and the markers that the DJ set.
//!
//! Every position is a frame of the take, so a lost block, a pause of the clock or a trimmed start
//! cannot move an entry away from its audio.

use serde::{Deserialize, Serialize};

/// A track that goes unheard for longer than this has stopped, not been cut or scratched.
const SILENCE_SECONDS: u64 = 5;
/// A CUE sheet counts time in these.
const CUE_FRAMES_PER_SECOND: u64 = 75;
const CUE_MAX_TRACKS: usize = 99;
const UNKNOWN_TITLE: &str = "Unknown track";

/// The log of one take. It is saved in the manifest, so it survives a crash.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TakeLog {
    pub tracks: Vec<TrackEntry>,
    pub markers: Vec<Marker>,
}

/// One track that was heard for long enough.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackEntry {
    /// The frame at which the track was first heard.
    pub start: u64,
    /// The frame at which it was last heard.
    pub end: u64,
    pub title: String,
    pub artist: String,
    /// 0 for Deck A, 1 for Deck B.
    pub deck: u8,
}

/// A position that the DJ marked, for example for vinyl.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marker {
    pub frame: u64,
    /// Empty for a marker without a name. The files then say "Marker 1".
    pub title: String,
}

impl TakeLog {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.markers.is_empty()
    }

    /// The log of the audio from `start` up to `end`, with positions counted from `start`.
    pub fn trimmed(&self, start: u64, end: u64) -> TakeLog {
        if end <= start {
            return TakeLog::default();
        }
        let mut tracks: Vec<TrackEntry> = self
            .tracks
            .iter()
            .filter(|track| track.end.max(track.start) > start && track.start < end)
            .map(|track| TrackEntry {
                start: track.start.clamp(start, end) - start,
                end: track.end.max(track.start).clamp(start, end) - start,
                ..track.clone()
            })
            .collect();
        tracks.sort_by_key(|track| track.start);
        let mut markers: Vec<Marker> = self
            .markers
            .iter()
            .filter(|marker| marker.frame >= start && marker.frame < end)
            .map(|marker| Marker {
                frame: marker.frame - start,
                title: marker.title.clone(),
            })
            .collect();
        markers.sort_by_key(|marker| marker.frame);
        TakeLog { tracks, markers }
    }
}

/// One deck as the recorder sees it now.
#[derive(Clone, Debug, Default)]
pub struct DeckNow {
    /// Changes with each load.
    pub load: u64,
    /// Frames that this load was heard in the master so far. It counts from the load, not from
    /// the take, and never goes down for one load.
    pub heard: u64,
    pub track: Option<TrackName>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackName {
    /// The same file has the same id.
    pub id: String,
    pub title: String,
    pub artist: String,
}

/// What the logger knows about the load on one deck.
#[derive(Default)]
struct Deck {
    load: u64,
    heard: u64,
    /// Frames heard towards an entry. Zero until the load is heard during the take.
    count: u64,
    /// The take frame at which this count began.
    start: u64,
    last_heard: u64,
    track: Option<TrackName>,
    /// The entry that this load extends.
    entry: Option<usize>,
}

struct Logged {
    /// `None` while the name has not arrived.
    id: Option<String>,
    entry: TrackEntry,
}

/// Turns what the decks play into the log of a take. Never call it from the audio thread.
pub struct TracklistLogger {
    sample_rate: u64,
    threshold: u64,
    /// The length of the take at the last observe.
    position: Option<u64>,
    decks: [Option<Deck>; 2],
    /// In the order of logging, so that the indexes of the decks stay valid.
    tracks: Vec<Logged>,
    markers: Vec<Marker>,
}

impl TracklistLogger {
    pub fn new(sample_rate: u32, threshold_seconds: u32) -> Self {
        Self {
            sample_rate: u64::from(sample_rate),
            threshold: u64::from(sample_rate) * u64::from(threshold_seconds),
            position: None,
            decks: [None, None],
            tracks: Vec::new(),
            markers: Vec::new(),
        }
    }

    /// `position` is the length of the take so far.
    pub fn observe(&mut self, position: u64, decks: [DeckNow; 2]) {
        let previous = self.position.replace(position);
        for (index, now) in (0u8..).zip(decks) {
            let slot = usize::from(index);
            let (mut deck, delta) = match self.decks[slot].take() {
                Some(deck) if deck.load == now.load => {
                    let delta = now.heard.saturating_sub(deck.heard);
                    (deck, delta)
                }
                _ => {
                    // A load that is new since the last observe was heard since then. At the
                    // first observe of the take, nothing was heard during the take yet.
                    let elapsed = previous.map_or(0, |previous| position.saturating_sub(previous));
                    let deck = Deck {
                        load: now.load,
                        ..Deck::default()
                    };
                    (deck, now.heard.min(elapsed))
                }
            };
            deck.heard = now.heard;
            if now.track.is_some() {
                deck.track = now.track;
            }
            if delta > 0 {
                self.hear(&mut deck, position, delta);
            }
            self.settle(&mut deck, index);
            self.decks[slot] = Some(deck);
        }
    }

    /// Returns the number of the new marker, or `None` within 1 s of the last one.
    pub fn mark(&mut self, frame: u64, title: String) -> Option<usize> {
        if let Some(last) = self.markers.last()
            && frame.abs_diff(last.frame) < self.sample_rate
        {
            return None;
        }
        self.markers.push(Marker { frame, title });
        Some(self.markers.len())
    }

    pub fn log(&self) -> TakeLog {
        let mut tracks: Vec<TrackEntry> = self.tracks.iter().map(|t| t.entry.clone()).collect();
        tracks.sort_by_key(|track| track.start);
        let mut markers = self.markers.clone();
        markers.sort_by_key(|marker| marker.frame);
        TakeLog { tracks, markers }
    }

    pub(super) fn set_threshold(&mut self, seconds: u32) {
        self.threshold = self.sample_rate * u64::from(seconds);
    }

    /// The id of each entry so far, in the order of logging. An entry never leaves.
    pub(super) fn ids(&self) -> impl Iterator<Item = Option<&str>> {
        self.tracks.iter().map(|logged| logged.id.as_deref())
    }

    /// Tracks and markers so far.
    pub fn counts(&self) -> (usize, usize) {
        (self.tracks.len(), self.markers.len())
    }

    fn hear(&self, deck: &mut Deck, position: u64, delta: u64) {
        let from = position.saturating_sub(delta);
        let silence = from.saturating_sub(deck.last_heard);
        if deck.count > 0 && silence > SILENCE_SECONDS * self.sample_rate {
            match deck.entry {
                // The mix moved on in the meantime, so the track has to earn a new entry.
                Some(index) if self.another_played_after(index) => {
                    deck.entry = None;
                    deck.count = 0;
                }
                Some(_) => {}
                // A tease.
                None => deck.count = 0,
            }
        }
        if deck.count == 0 {
            deck.start = from;
        }
        deck.count = deck.count.saturating_add(delta);
        deck.last_heard = position;
    }

    /// Gives a heard load its entry, then moves the end and fills in a late name.
    fn settle(&mut self, deck: &mut Deck, index: u8) {
        if deck.count == 0 {
            return;
        }
        if deck.entry.is_none() {
            let name = deck.track.as_ref();
            deck.entry = name.and_then(|name| self.repeat_of(&name.id, deck.start));
        }
        if deck.entry.is_none() && deck.count >= self.threshold {
            deck.entry = Some(self.tracks.len());
            self.tracks.push(Logged {
                id: None,
                entry: TrackEntry {
                    start: deck.start,
                    end: deck.last_heard,
                    title: UNKNOWN_TITLE.to_owned(),
                    artist: String::new(),
                    deck: index,
                },
            });
        }
        let Some(logged) = deck.entry.and_then(|i| self.tracks.get_mut(i)) else {
            return;
        };
        logged.entry.end = logged.entry.end.max(deck.last_heard);
        if logged.id.is_none()
            && let Some(name) = &deck.track
        {
            logged.id = Some(name.id.clone());
            logged.entry.title = title_or_unknown(&name.title);
            logged.entry.artist.clone_from(&name.artist);
        }
    }

    /// The entry that a rewind or a reload of this track continues: its last one, if no other
    /// track or marker started between that entry and `from`.
    fn repeat_of(&self, id: &str, from: u64) -> Option<usize> {
        let same = |logged: &Logged| logged.id.as_deref() == Some(id);
        let (index, last) = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, logged)| same(logged))
            .max_by_key(|(_, logged)| logged.entry.start)?;
        let between = |frame: u64| frame > last.entry.start && frame <= from;
        let broken = self.markers.iter().any(|marker| between(marker.frame))
            || self
                .tracks
                .iter()
                .any(|other| !same(other) && between(other.entry.start));
        (!broken).then_some(index)
    }

    fn another_played_after(&self, index: usize) -> bool {
        let Some(mine) = self.tracks.get(index) else {
            return false;
        };
        self.tracks.iter().any(|other| {
            (mine.id.is_none() || other.id != mine.id)
                && other.entry.start > mine.entry.start
                && other.entry.end > mine.entry.end
        })
    }
}

/// How the player reads the audio file that a CUE sheet names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CueKind {
    /// Also for FLAC.
    Wave,
    Mp3,
}

/// A track or a marker, as the text files list them.
struct Line {
    frame: u64,
    title: String,
    artist: String,
}

/// Tracks and markers as one list by position.
fn lines(log: &TakeLog) -> Vec<Line> {
    let mut markers: Vec<&Marker> = log.markers.iter().collect();
    markers.sort_by_key(|marker| marker.frame);
    let tracks = log.tracks.iter().map(|track| Line {
        frame: track.start,
        title: title_or_unknown(&track.title),
        artist: clean(&track.artist),
    });
    let markers = (1..).zip(markers).map(|(number, marker)| Line {
        frame: marker.frame,
        title: marker_title(marker, number),
        artist: String::new(),
    });
    let mut lines: Vec<Line> = tracks.chain(markers).collect();
    lines.sort_by_key(|line| line.frame);
    lines
}

/// One time per line in units of `1 / per_second` s, rounded down. The first is moved to 0 and
/// each one is later than the one before.
fn rising_times(lines: &[Line], sample_rate: u32, per_second: u64) -> Vec<u128> {
    let rate = u128::from(sample_rate.max(1));
    let mut next = 0;
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let exact = u128::from(line.frame) * u128::from(per_second) / rate;
            let time = if index == 0 { 0 } else { exact.max(next) };
            next = time + 1;
            time
        })
        .collect()
}

/// Makes a name safe for a text file of one line per entry.
fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\r' | '\n' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

fn title_or_unknown(title: &str) -> String {
    let title = clean(title);
    if title.trim().is_empty() {
        UNKNOWN_TITLE.to_owned()
    } else {
        title
    }
}

fn marker_title(marker: &Marker, number: usize) -> String {
    let title = clean(&marker.title);
    if title.trim().is_empty() {
        format!("Marker {number}")
    } else {
        title
    }
}

/// A CUE string has no escape for a quote.
fn cue_text(text: &str) -> String {
    clean(text).replace('"', "'")
}

pub fn cue_sheet(
    log: &TakeLog,
    sample_rate: u32,
    title: &str,
    audio_file: &str,
    kind: CueKind,
) -> String {
    let kind = match kind {
        CueKind::Wave => "WAVE",
        CueKind::Mp3 => "MP3",
    };
    let mut lines = lines(log);
    if lines.is_empty() {
        lines.push(Line {
            frame: 0,
            title: title.to_owned(),
            artist: String::new(),
        });
    }
    let mut sheet = format!("TITLE \"{}\"\r\n", cue_text(title));
    let missing = lines.len().saturating_sub(CUE_MAX_TRACKS);
    if missing > 0 {
        sheet.push_str(&format!(
            "REM Tracks left out: {missing}. A CUE sheet holds {CUE_MAX_TRACKS}.\r\n"
        ));
        lines.truncate(CUE_MAX_TRACKS);
    }
    sheet.push_str(&format!("FILE \"{}\" {kind}\r\n", cue_text(audio_file)));
    let times = rising_times(&lines, sample_rate, CUE_FRAMES_PER_SECOND);
    let per_second = u128::from(CUE_FRAMES_PER_SECOND);
    for (number, (line, time)) in (1usize..).zip(lines.iter().zip(times)) {
        sheet.push_str(&format!("  TRACK {number:02} AUDIO\r\n"));
        sheet.push_str(&format!("    TITLE \"{}\"\r\n", cue_text(&line.title)));
        if !line.artist.trim().is_empty() {
            sheet.push_str(&format!("    PERFORMER \"{}\"\r\n", cue_text(&line.artist)));
        }
        let seconds = time / per_second;
        sheet.push_str(&format!(
            "    INDEX 01 {:02}:{:02}:{:02}\r\n",
            seconds / 60,
            seconds % 60,
            time % per_second
        ));
    }
    sheet
}

/// The list to paste into a YouTube or Mixcloud description.
pub fn text_list(log: &TakeLog, sample_rate: u32) -> String {
    let lines = lines(log);
    let times = rising_times(&lines, sample_rate, 1);
    let hours = times.last().is_some_and(|&last| last >= 3600);
    let mut text = String::new();
    for (line, time) in lines.iter().zip(times) {
        if hours {
            let (h, m, s) = (time / 3600, time / 60 % 60, time % 60);
            text.push_str(&format!("{h}:{m:02}:{s:02} "));
        } else {
            text.push_str(&format!("{}:{:02} ", time / 60, time % 60));
        }
        if !line.artist.trim().is_empty() {
            text.push_str(&format!("{} - ", line.artist));
        }
        text.push_str(&line.title);
        text.push('\n');
    }
    text
}

#[derive(Serialize)]
struct JsonLog<'a> {
    version: u32,
    title: &'a str,
    sample_rate: u32,
    duration_seconds: f64,
    files: &'a [String],
    tracks: Vec<JsonTrack>,
    markers: Vec<JsonMarker>,
}

#[derive(Serialize)]
struct JsonTrack {
    number: usize,
    artist: String,
    title: String,
    deck: &'static str,
    start_seconds: f64,
    end_seconds: f64,
    start_frame: u64,
    end_frame: u64,
}

#[derive(Serialize)]
struct JsonMarker {
    number: usize,
    title: String,
    seconds: f64,
    frame: u64,
}

/// Everything in the log with its exact position, for other programs.
pub fn json_manifest(
    log: &TakeLog,
    sample_rate: u32,
    title: &str,
    frames: u64,
    files: &[String],
) -> String {
    let seconds = |frame: u64| frame as f64 / f64::from(sample_rate.max(1));
    let mut tracks: Vec<&TrackEntry> = log.tracks.iter().collect();
    tracks.sort_by_key(|track| track.start);
    let mut markers: Vec<&Marker> = log.markers.iter().collect();
    markers.sort_by_key(|marker| marker.frame);
    let manifest = JsonLog {
        version: 1,
        title,
        sample_rate,
        duration_seconds: seconds(frames),
        files,
        tracks: (1..)
            .zip(tracks)
            .map(|(number, track)| JsonTrack {
                number,
                artist: track.artist.clone(),
                title: track.title.clone(),
                deck: if track.deck == 0 { "A" } else { "B" },
                start_seconds: seconds(track.start),
                end_seconds: seconds(track.end),
                start_frame: track.start,
                end_frame: track.end,
            })
            .collect(),
        markers: (1..)
            .zip(markers)
            .map(|(number, marker)| JsonMarker {
                number,
                title: marker_title(marker, number),
                seconds: seconds(marker.frame),
                frame: marker.frame,
            })
            .collect(),
    };
    // Text and finite numbers only, so this cannot fail.
    serde_json::to_string_pretty(&manifest).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A low rate keeps the numbers readable: 1000 frames are one second.
    const RATE: u32 = 1000;
    const S: u64 = RATE as u64;
    const A: usize = 0;
    const B: usize = 1;

    struct Sim {
        logger: TracklistLogger,
        position: u64,
        step: u64,
        decks: [DeckNow; 2],
    }

    impl Sim {
        fn new(step: u64) -> Self {
            let mut sim = Self {
                logger: TracklistLogger::new(RATE, 30),
                position: 0,
                step,
                decks: Default::default(),
            };
            sim.logger.observe(0, sim.decks.clone());
            sim
        }

        fn load(&mut self, deck: usize, id: &str) {
            self.decks[deck] = DeckNow {
                load: self.decks[deck].load + 1,
                heard: 0,
                track: Some(name(id)),
            };
        }

        fn run(&mut self, seconds: u64, heard: &[usize]) {
            let end = self.position + seconds * S;
            while self.position < end {
                let step = self.step.min(end - self.position);
                self.position += step;
                for &deck in heard {
                    self.decks[deck].heard += step;
                }
                self.logger.observe(self.position, self.decks.clone());
            }
        }

        /// Title, start second and end second of each entry.
        fn entries(&self) -> Vec<(String, u64, u64)> {
            let log = self.logger.log();
            log.tracks
                .into_iter()
                .map(|t| (t.title, t.start / S, t.end / S))
                .collect()
        }
    }

    fn name(id: &str) -> TrackName {
        TrackName {
            id: id.to_owned(),
            title: id.to_owned(),
            artist: String::new(),
        }
    }

    fn entry(title: &str, start: u64, end: u64) -> (String, u64, u64) {
        (title.to_owned(), start, end)
    }

    fn track(start: u64, title: &str, artist: &str) -> TrackEntry {
        TrackEntry {
            start,
            end: start + 1,
            title: title.to_owned(),
            artist: artist.to_owned(),
            deck: 0,
        }
    }

    fn marker(frame: u64, title: &str) -> Marker {
        Marker {
            frame,
            title: title.to_owned(),
        }
    }

    #[test]
    fn an_entry_starts_where_the_track_was_first_heard() {
        for step in [10, 3 * S] {
            let mut sim = Sim::new(step);
            sim.load(A, "one");
            sim.run(9, &[]);
            sim.run(29, &[A]);
            assert!(sim.entries().is_empty(), "step {step}");
            sim.run(1, &[A]);
            assert_eq!(sim.entries(), [entry("one", 9, 39)], "step {step}");
        }
    }

    #[test]
    fn a_track_that_already_played_starts_at_the_take() {
        let mut logger = TracklistLogger::new(RATE, 30);
        let mut deck = DeckNow {
            load: 7,
            heard: 180 * S,
            track: Some(name("mid")),
        };
        logger.observe(0, [deck.clone(), DeckNow::default()]);
        deck.heard += 40 * S;
        logger.observe(40 * S, [deck, DeckNow::default()]);
        let log = logger.log();
        assert_eq!((log.tracks[0].start, log.tracks[0].end), (0, 40 * S));
    }

    #[test]
    fn a_tease_resets_but_a_short_cut_does_not() {
        let mut sim = Sim::new(10);
        sim.load(A, "teased");
        sim.run(20, &[A]);
        sim.run(6, &[]);
        sim.run(20, &[A]);
        assert!(sim.entries().is_empty());
        sim.run(4, &[]);
        sim.run(10, &[A]);
        assert_eq!(sim.entries(), [entry("teased", 26, 60)]);
    }

    #[test]
    fn a_blend_lists_both_tracks_by_start() {
        let mut sim = Sim::new(10);
        sim.load(B, "first");
        sim.run(10, &[B]);
        sim.load(A, "second");
        sim.run(40, &[A, B]);
        assert_eq!(
            sim.entries(),
            [entry("first", 0, 50), entry("second", 10, 50)]
        );
        assert_eq!(sim.logger.log().tracks[0].deck, 1);
    }

    #[test]
    fn a_rewind_or_reload_keeps_one_entry() {
        let mut sim = Sim::new(10);
        sim.load(A, "wheel");
        sim.run(40, &[A]);
        sim.run(20, &[]);
        sim.run(5, &[A]);
        sim.load(A, "wheel");
        sim.run(40, &[A]);
        sim.load(B, "wheel");
        sim.run(40, &[B]);
        assert_eq!(sim.entries(), [entry("wheel", 0, 145)]);
    }

    #[test]
    fn another_track_or_a_marker_in_between_gives_a_new_entry() {
        let mut sim = Sim::new(10);
        sim.load(A, "a");
        sim.run(40, &[A]);
        sim.load(B, "b");
        sim.run(40, &[B]);
        sim.load(A, "a");
        sim.run(40, &[A]);
        assert_eq!(
            sim.entries(),
            [entry("a", 0, 40), entry("b", 40, 80), entry("a", 80, 120)]
        );
        assert_eq!(sim.logger.mark(sim.position, String::new()), Some(1));
        sim.load(A, "a");
        sim.run(40, &[A]);
        assert_eq!(sim.entries().len(), 4);
    }

    #[test]
    fn the_same_load_returns_after_another_track() {
        let mut sim = Sim::new(10);
        sim.load(A, "a");
        sim.load(B, "b");
        sim.run(40, &[A]);
        sim.run(40, &[B]);
        sim.run(10, &[A]);
        assert_eq!(sim.entries(), [entry("a", 0, 40), entry("b", 40, 80)]);
        sim.run(20, &[A]);
        assert_eq!(sim.entries()[2], entry("a", 80, 110));
    }

    #[test]
    fn a_late_name_replaces_unknown() {
        let mut sim = Sim::new(10);
        sim.load(A, "late");
        sim.decks[A].track = None;
        sim.run(40, &[A]);
        assert_eq!(sim.entries(), [entry(UNKNOWN_TITLE, 0, 40)]);
        sim.decks[A].track = Some(name("late"));
        sim.run(1, &[A]);
        assert_eq!(sim.entries(), [entry("late", 0, 41)]);
    }

    #[test]
    fn markers_need_a_second_between_them() {
        let mut logger = TracklistLogger::new(RATE, 30);
        assert_eq!(logger.mark(5 * S, "x".to_owned()), Some(1));
        assert_eq!(logger.mark(5 * S + 999, String::new()), None);
        assert_eq!(logger.mark(6 * S, String::new()), Some(2));
        assert_eq!(logger.log().markers.len(), 2);
    }

    #[test]
    fn trim_clamps_and_removes() {
        let span = |start, end| TrackEntry {
            start,
            end,
            ..TrackEntry::default()
        };
        let log = TakeLog {
            tracks: vec![span(0, 100), span(50, 150), span(180, 300), span(200, 250)],
            markers: vec![marker(99, ""), marker(100, ""), marker(200, "")],
        };
        let cut = log.trimmed(100, 200);
        let spans: Vec<_> = cut.tracks.iter().map(|t| (t.start, t.end)).collect();
        assert_eq!(spans, [(0, 50), (80, 100)]);
        assert_eq!(cut.markers, [marker(0, "")]);
        assert!(!cut.is_empty());
        assert!(log.trimmed(200, 100).is_empty());
    }

    #[test]
    fn a_damaged_log_does_not_panic() {
        let log: TakeLog = serde_json::from_str(
            r#"{"tracks":[{"start":18446744073709551615,"end":3},{"start":9,"end":1,"deck":9},{}],
                "markers":[{"frame":18446744073709551615},{}]}"#,
        )
        .unwrap();
        for rate in [0, 1, u32::MAX] {
            cue_sheet(&log, rate, "set", "set.wav", CueKind::Wave);
            text_list(&log, rate);
            json_manifest(&log, rate, "set", u64::MAX, &[]);
        }
        log.trimmed(0, u64::MAX);
        log.trimmed(u64::MAX, 0);
        assert_eq!(
            serde_json::from_str::<TakeLog>("{}").unwrap(),
            TakeLog::default()
        );
    }

    #[test]
    fn cue_times_are_whole_cd_frames() {
        for rate in [44_100u32, 48_000, 96_000] {
            let r = u64::from(rate);
            let log = TakeLog {
                tracks: vec![
                    track(5 * r, "moved to 0", ""),
                    track(61 * r + r / 75, "one", ""),
                    track(61 * r + r / 75 + 1, "same CD frame", ""),
                    track(6005 * r - 1, "rounded down", ""),
                ],
                markers: Vec::new(),
            };
            let sheet = cue_sheet(&log, rate, "set", "set.wav", CueKind::Wave);
            let times: Vec<&str> = sheet
                .lines()
                .filter_map(|line| line.trim().strip_prefix("INDEX 01 "))
                .collect();
            assert_eq!(times, ["00:00:00", "01:01:01", "01:01:02", "100:04:74"]);
        }
    }

    #[test]
    fn cue_holds_99_tracks() {
        let log = TakeLog {
            tracks: (0..104).map(|i| track(i * S, "t", "")).collect(),
            markers: Vec::new(),
        };
        let sheet = cue_sheet(&log, RATE, "set", "set.mp3", CueKind::Mp3);
        assert!(sheet.contains("FILE \"set.mp3\" MP3\r\n"));
        assert!(sheet.contains("REM Tracks left out: 5."));
        assert!(sheet.contains("TRACK 99 AUDIO"));
        assert!(!sheet.contains("TRACK 100"));
    }

    #[test]
    fn names_are_safe_and_unicode_survives() {
        let log = TakeLog {
            tracks: vec![track(0, "東京 Dub 🔊", "Señor \"Ñandú\"\r\n\u{7}")],
            markers: vec![marker(2 * S, "")],
        };
        assert_eq!(
            cue_sheet(&log, RATE, "A \"set\"", "a.flac", CueKind::Wave),
            "TITLE \"A 'set'\"\r\nFILE \"a.flac\" WAVE\r\n\
             \x20 TRACK 01 AUDIO\r\n    TITLE \"東京 Dub 🔊\"\r\n\
             \x20   PERFORMER \"Señor 'Ñandú'  \"\r\n    INDEX 01 00:00:00\r\n\
             \x20 TRACK 02 AUDIO\r\n    TITLE \"Marker 1\"\r\n    INDEX 01 00:02:00\r\n"
        );
        assert_eq!(
            text_list(&log, RATE),
            "0:00 Señor \"Ñandú\"   - 東京 Dub 🔊\n0:02 Marker 1\n"
        );
        let json = json_manifest(&log, RATE, "set", 3 * S, &["a.flac".to_owned()]);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["duration_seconds"], 3.0);
        assert_eq!(value["tracks"][0]["title"], "東京 Dub 🔊");
        assert_eq!(value["tracks"][0]["deck"], "A");
        assert_eq!(value["markers"][0]["seconds"], 2.0);
    }

    #[test]
    fn text_times_start_at_zero_and_rise() {
        let log = TakeLog {
            tracks: vec![
                track(7 * S, "a", ""),
                track(7 * S, "b", ""),
                track(3600 * S, "c", ""),
            ],
            markers: Vec::new(),
        };
        assert_eq!(text_list(&log, RATE), "0:00:00 a\n0:00:07 b\n1:00:00 c\n");
        assert_eq!(text_list(&TakeLog::default(), RATE), "");
        let empty = cue_sheet(&TakeLog::default(), RATE, "set", "s.wav", CueKind::Wave);
        assert!(empty.contains("TRACK 01 AUDIO\r\n    TITLE \"set\"\r\n    INDEX 01 00:00:00"));
    }
}

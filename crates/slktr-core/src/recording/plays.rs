//! Counts the tracks that the audience really heard, with the rule of the tracklist, whether or
//! not a take runs.

use super::tracklist::{DeckNow, TrackName, TracklistLogger};

/// Time is counted in microseconds, because the audio rate can change between two tracks.
const UNITS_PER_SECOND: u32 = 1_000_000;

/// One deck as [`PlayCounter::observe`] sees it.
#[derive(Clone, Debug, Default)]
pub struct HeardDeck {
    /// Changes with each load.
    pub load: u64,
    /// Frames that this load was heard in the master so far.
    pub frames: u64,
    /// The `path_cache_key` of the loaded file, once it is known.
    pub key: Option<String>,
}

#[derive(Clone, Copy, Default)]
struct Heard {
    load: u64,
    frames: u64,
    units: u64,
}

/// Turns what the decks play into plays. Never call it from the audio thread.
pub struct PlayCounter {
    logger: TracklistLogger,
    clock: Option<f64>,
    position: u64,
    decks: [Heard; 2],
    /// For each entry of the logger, whether its play was returned.
    told: Vec<bool>,
}

impl PlayCounter {
    pub fn new(threshold_seconds: u32) -> Self {
        Self {
            logger: TracklistLogger::new(UNITS_PER_SECOND, threshold_seconds),
            clock: None,
            position: 0,
            decks: Default::default(),
            told: Vec::new(),
        }
    }

    /// `clock` is the rendered time of the audio engine in seconds. Returns the key of each track
    /// that now counts as played. A rewind, a reload or the other deck continues a play until
    /// another track was heard.
    pub fn observe(
        &mut self,
        threshold_seconds: u32,
        clock: f64,
        sample_rate: u32,
        decks: [HeardDeck; 2],
    ) -> Vec<String> {
        let units = |seconds: f64| (seconds * f64::from(UNITS_PER_SECOND)) as u64;
        // The clock can step back when the audio rate changes.
        let passed = self.clock.replace(clock).map_or(0.0, |last| clock - last);
        self.position += units(passed.max(0.0));
        self.logger.set_threshold(threshold_seconds);
        let now = std::array::from_fn(|index| {
            let deck = &decks[index];
            let heard = &mut self.decks[index];
            if heard.load != deck.load {
                *heard = Heard {
                    load: deck.load,
                    ..Heard::default()
                };
            }
            let frames = deck.frames.saturating_sub(heard.frames);
            heard.frames = deck.frames;
            heard.units += units(frames as f64 / f64::from(sample_rate.max(1)));
            DeckNow {
                load: deck.load,
                heard: heard.units,
                track: deck.key.clone().map(|id| TrackName {
                    id,
                    ..TrackName::default()
                }),
            }
        });
        self.logger.observe(self.position, now);
        let mut plays = Vec::new();
        for (index, id) in self.logger.ids().enumerate() {
            if self.told.len() == index {
                self.told.push(false);
            }
            if let (false, Some(id)) = (self.told[index], id) {
                self.told[index] = true;
                plays.push(id.to_owned());
            }
        }
        plays
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mix in steps of half a second, at a rate that can change.
    struct Mix {
        counter: PlayCounter,
        clock: f64,
        rate: u32,
        decks: [HeardDeck; 2],
    }

    impl Mix {
        fn new() -> Self {
            let mut mix = Self {
                counter: PlayCounter::new(10),
                clock: 0.0,
                rate: 48_000,
                decks: Default::default(),
            };
            mix.play(1.0, &[]);
            mix
        }

        fn load(&mut self, deck: usize, key: &str) {
            self.decks[deck] = HeardDeck {
                load: self.decks[deck].load + 1,
                frames: 0,
                key: Some(key.to_owned()),
            };
        }

        /// Time passes, and the audience hears these decks.
        fn play(&mut self, seconds: f64, heard: &[usize]) -> Vec<String> {
            let mut plays = Vec::new();
            for _ in 0..(seconds * 2.0) as usize {
                self.clock += 0.5;
                for deck in heard {
                    self.decks[*deck].frames += u64::from(self.rate) / 2;
                }
                let decks = self.decks.clone();
                plays.extend(self.counter.observe(10, self.clock, self.rate, decks));
            }
            plays
        }
    }

    #[test]
    fn one_play_counts_once() {
        let mut mix = Mix::new();
        mix.load(0, "a");
        assert!(mix.play(9.0, &[0]).is_empty(), "a tease is not a play");
        assert_eq!(mix.play(5.0, &[0]), ["a"]);
        assert!(mix.play(200.0, &[0]).is_empty());
        mix.play(30.0, &[]);
        mix.load(0, "a");
        mix.load(1, "a");
        assert!(mix.play(60.0, &[0, 1]).is_empty(), "the same play goes on");

        mix.load(1, "b");
        assert_eq!(mix.play(20.0, &[0, 1]), ["b"]);
        mix.play(10.0, &[1]);
        mix.load(0, "a");
        assert_eq!(mix.play(20.0, &[0]), ["a"], "a second play in the set");
    }

    #[test]
    fn what_the_audience_does_not_hear_is_no_play() {
        let mut mix = Mix::new();
        mix.load(0, "a");
        mix.load(1, "b");
        assert_eq!(mix.play(60.0, &[1]), ["b"]);
        for _ in 0..10 {
            assert!(mix.play(4.0, &[0]).is_empty());
            mix.play(8.0, &[]);
        }
    }

    #[test]
    fn a_late_name_and_a_new_audio_rate_lose_nothing() {
        let mut mix = Mix::new();
        mix.load(0, "a");
        mix.decks[0].key = None;
        assert!(mix.play(15.0, &[0]).is_empty());
        mix.decks[0].key = Some("a".into());
        assert_eq!(mix.play(1.0, &[0]), ["a"]);
        mix.play(10.0, &[]);

        mix.load(1, "b");
        mix.play(5.0, &[1]);
        mix.rate = 44_100;
        mix.clock = 2.0;
        assert!(mix.play(4.0, &[1]).is_empty());
        assert_eq!(mix.play(3.0, &[1]), ["b"]);
    }
}

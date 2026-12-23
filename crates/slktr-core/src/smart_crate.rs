//! Rule-based Smart Crates: persisted definitions and a pure, in-memory query engine.
//!
//! Every evaluation function here is side-effect free and reads only the supplied library and
//! [`TrackAnalysisCache`]; nothing touches the filesystem or panics on malformed rules.

use crate::library::LibraryState;
use crate::track_meta::{
    HarmonicMatch, ImportedPlaylist, MusicalKey, TrackAnalysis, TrackAnalysisCache, path_cache_key,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// How multiple rules in one Smart Crate combine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    /// Every rule must match.
    #[default]
    All,
    /// At least one rule must match.
    Any,
}

/// Case-insensitive text comparison used by genre and riddim/tag rules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextMatchOp {
    #[default]
    Contains,
    Equals,
    NotContains,
    NotEquals,
}

/// One predicate in a Smart Crate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "field", rename_all = "snake_case")]
pub enum SmartCrateRule {
    /// Inclusive effective-BPM range. `half_double` also checks 2× and ½× the track tempo.
    Bpm {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        #[serde(default)]
        half_double: bool,
    },
    /// Musical key match in standard, Camelot or Open Key notation.
    Key {
        key: String,
        #[serde(default)]
        harmonic: bool,
    },
    /// Case-insensitive comparison against [`TrackAnalysis::genre`].
    Genre {
        #[serde(default)]
        op: TextMatchOp,
        value: String,
    },
    /// Case-insensitive comparison against [`TrackAnalysis::riddim`] and [`TrackAnalysis::tags`].
    RiddimTag {
        #[serde(default)]
        op: TextMatchOp,
        value: String,
    },
}

/// A persisted, rule-based crate. An empty rule list matches zero tracks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SmartCrate {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub match_mode: MatchMode,
    #[serde(default)]
    pub rules: Vec<SmartCrateRule>,
}

/// Evaluates one rule against a track's analysis. Missing/invalid metadata never panics and
/// matches only where the negated text operators explicitly allow it.
pub fn evaluate_rule(rule: &SmartCrateRule, analysis: Option<&TrackAnalysis>) -> bool {
    match rule {
        SmartCrateRule::Bpm {
            min,
            max,
            half_double,
        } => evaluate_bpm(*min, *max, *half_double, analysis),
        SmartCrateRule::Key { key, harmonic } => evaluate_key(key, *harmonic, analysis),
        SmartCrateRule::Genre { op, value } => evaluate_genre(*op, value, analysis),
        SmartCrateRule::RiddimTag { op, value } => evaluate_riddim_tag(*op, value, analysis),
    }
}

/// Evaluates a Smart Crate. Empty rule sets never match; otherwise all rules must match under
/// [`MatchMode::All`] and at least one must match under [`MatchMode::Any`].
pub fn track_matches_smart_crate(
    smart_crate: &SmartCrate,
    analysis: Option<&TrackAnalysis>,
) -> bool {
    if smart_crate.rules.is_empty() {
        return false;
    }
    match smart_crate.match_mode {
        MatchMode::All => smart_crate
            .rules
            .iter()
            .all(|rule| evaluate_rule(rule, analysis)),
        MatchMode::Any => smart_crate
            .rules
            .iter()
            .any(|rule| evaluate_rule(rule, analysis)),
    }
}

/// Returns deterministic, ordered, deduplicated normalized `path_cache_key`s for every local and
/// imported track matching `smart_crate`.
pub fn evaluate_smart_crate(
    library: &LibraryState,
    analysis: &TrackAnalysisCache,
    smart_crate: &SmartCrate,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut matched = Vec::new();
    for entry in &library.entries {
        push_matched_path(
            &mut matched,
            &mut seen,
            smart_crate,
            &entry.path,
            analysis.get(&entry.path),
        );
    }
    for virtual_crate in &library.virtual_crates {
        for playlist in &virtual_crate.playlists {
            collect_virtual_playlist_matches(
                playlist,
                smart_crate,
                analysis,
                &mut matched,
                &mut seen,
            );
        }
    }
    matched
}

/// Returns `(smart_crate_id, matching_track_count)` in persisted smart crate order.
pub fn evaluate_smart_crate_counts(
    library: &LibraryState,
    analysis: &TrackAnalysisCache,
) -> Vec<(String, usize)> {
    library
        .smart_crates
        .iter()
        .map(|smart_crate| {
            (
                smart_crate.id.clone(),
                evaluate_smart_crate(library, analysis, smart_crate).len(),
            )
        })
        .collect()
}

/// Builds a clean, URL/slug-safe ID from `name` that does not collide with `existing_ids`.
pub fn make_smart_crate_id(name: &str, existing_ids: &[&str]) -> String {
    let mut slug = String::new();
    let mut pending_separator = false;
    for character in name.trim().chars() {
        if character.is_ascii_alphanumeric() {
            if pending_separator && !slug.is_empty() {
                slug.push('-');
            }
            pending_separator = false;
            slug.push(character.to_ascii_lowercase());
        } else {
            pending_separator = true;
        }
    }
    if slug.is_empty() {
        slug.push_str("smart-crate");
    }
    let taken = |candidate: &str| {
        existing_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(candidate))
    };
    if !taken(&slug) {
        return slug;
    }
    let mut suffix = 2_u32;
    loop {
        let candidate = format!("{slug}-{suffix}");
        if !taken(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

fn evaluate_bpm(
    min: Option<f64>,
    max: Option<f64>,
    half_double: bool,
    analysis: Option<&TrackAnalysis>,
) -> bool {
    let Some(bpm) = analysis.and_then(TrackAnalysis::effective_bpm) else {
        return false;
    };
    let min = min.filter(|value| value.is_finite());
    let max = max.filter(|value| value.is_finite());
    if min.is_none() && max.is_none() {
        return false;
    }
    let (lower, upper) = match (min, max) {
        (Some(min), Some(max)) if min > max => (Some(max), Some(min)),
        (min, max) => (min, max),
    };
    let in_range = |candidate: f64| {
        candidate.is_finite()
            && lower.is_none_or(|bound| candidate >= bound)
            && upper.is_none_or(|bound| candidate <= bound)
    };
    if half_double {
        [bpm, bpm * 2.0, bpm * 0.5].into_iter().any(in_range)
    } else {
        in_range(bpm)
    }
}

fn evaluate_key(key: &str, harmonic: bool, analysis: Option<&TrackAnalysis>) -> bool {
    let Some(target) = MusicalKey::parse(key) else {
        return false;
    };
    let Some(track_key) = analysis.and_then(|analysis| analysis.key) else {
        return false;
    };
    if harmonic {
        track_key.harmonic_match(target) != HarmonicMatch::None
    } else {
        track_key == target
    }
}

fn normalize_lower(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_lowercase())
}

fn evaluate_genre(op: TextMatchOp, value: &str, analysis: Option<&TrackAnalysis>) -> bool {
    let Some(needle) = normalize_lower(value) else {
        return false;
    };
    let genre = analysis
        .and_then(|analysis| analysis.genre.as_deref())
        .and_then(normalize_lower);
    match op {
        TextMatchOp::Contains => genre.is_some_and(|genre| genre.contains(needle.as_str())),
        TextMatchOp::Equals => genre.is_some_and(|genre| genre == needle),
        TextMatchOp::NotContains => genre.is_none_or(|genre| !genre.contains(needle.as_str())),
        TextMatchOp::NotEquals => genre.is_none_or(|genre| genre != needle),
    }
}

fn evaluate_riddim_tag(op: TextMatchOp, value: &str, analysis: Option<&TrackAnalysis>) -> bool {
    let Some(needle) = normalize_lower(value) else {
        return false;
    };
    let mut candidates = Vec::new();
    if let Some(analysis) = analysis {
        if let Some(riddim) = analysis.riddim.as_deref().and_then(normalize_lower) {
            candidates.push(riddim);
        }
        for tag in &analysis.tags {
            if let Some(tag) = normalize_lower(tag) {
                candidates.push(tag);
            }
        }
    }
    match op {
        TextMatchOp::Contains => candidates
            .iter()
            .any(|candidate| candidate.contains(needle.as_str())),
        TextMatchOp::Equals => candidates.contains(&needle),
        TextMatchOp::NotContains => candidates
            .iter()
            .all(|candidate| !candidate.contains(needle.as_str())),
        TextMatchOp::NotEquals => !candidates.contains(&needle),
    }
}

fn push_matched_path(
    matched: &mut Vec<String>,
    seen: &mut HashSet<String>,
    smart_crate: &SmartCrate,
    path: &Path,
    analysis: Option<&TrackAnalysis>,
) {
    if !track_matches_smart_crate(smart_crate, analysis) {
        return;
    }
    let key = path_cache_key(path);
    if seen.insert(key.clone()) {
        matched.push(key);
    }
}

fn collect_virtual_playlist_matches(
    playlist: &ImportedPlaylist,
    smart_crate: &SmartCrate,
    analysis: &TrackAnalysisCache,
    matched: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    for track in &playlist.tracks {
        let track_analysis = analysis.get(&track.path).or(Some(&track.analysis));
        push_matched_path(matched, seen, smart_crate, &track.path, track_analysis);
    }
    for child in &playlist.children {
        collect_virtual_playlist_matches(child, smart_crate, analysis, matched, seen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crate_list::{CrateEntry, CrateReference, MediaKind, VirtualCrate};
    use crate::track_meta::{
        FileFingerprint, ImportSource, ImportedPlaylist, ImportedTrack, KeyNotation, LibraryRowId,
        LibrarySidebarSelection, LibrarySortColumn, LibraryViewCache, SortDirection,
    };
    use std::path::{Path, PathBuf};

    fn analysis_with(bpm: Option<f64>, key: Option<&str>) -> TrackAnalysis {
        let mut analysis = TrackAnalysis::default();
        if let Some(bpm) = bpm {
            analysis.set_bpm(bpm, 0.9);
        }
        if let Some(key) = key {
            analysis.set_key(MusicalKey::parse(key).unwrap(), 0.9);
        }
        analysis
    }

    fn entry(path: &str, title: &str) -> CrateEntry {
        CrateEntry {
            path: PathBuf::from(path),
            title: title.to_owned(),
            artist: None,
            format: "FLAC".to_owned(),
            duration: Some(180.0),
            media_kind: MediaKind::Audio,
            thumb_hash: None,
        }
    }

    fn sample_library() -> (LibraryState, TrackAnalysisCache) {
        let mut library = LibraryState::new();
        library.entries = vec![
            entry("Library/Dub/Alpha.flac", "Alpha"),
            entry("Library/Dub/Beta.wav", "Beta"),
            entry("Library/Jungle/Gamma.flac", "Gamma"),
        ];
        let mut cache = TrackAnalysisCache::new();

        let mut alpha = analysis_with(Some(140.0), Some("Am"));
        alpha.genre = Some("Dub / Roots".into());
        alpha.riddim = Some("Sleng Teng".into());
        alpha.tags = vec!["Roots".into()];
        cache.insert_analysis(library.entries[0].path.clone(), alpha);

        let mut beta = analysis_with(Some(70.0), Some("C"));
        beta.genre = Some("Reggae".into());
        beta.riddim = Some("Sleng Teng".into());
        beta.tags = vec!["Steppers".into()];
        cache.insert_analysis(library.entries[1].path.clone(), beta);

        let mut gamma = analysis_with(Some(174.0), Some("F#m"));
        gamma.genre = Some("Jungle".into());
        cache.insert_analysis(library.entries[2].path.clone(), gamma);

        let mut delta = ImportedTrack::new(PathBuf::from("Imported/Delta.wav"));
        delta.title = "Delta".into();
        delta.analysis = analysis_with(Some(140.0), Some("8A"));
        delta.analysis.genre = Some("Dub".into());
        delta.analysis.riddim = Some("Sleng Teng".into());
        delta.analysis.tags = vec!["Roots".into()];

        // Duplicate local path inside an imported tree must collapse to one path key.
        let duplicate = ImportedTrack::new(library.entries[0].path.clone());
        let mut playlist = ImportedPlaylist::new("Set");
        playlist.tracks.push(delta);
        playlist.tracks.push(duplicate);
        library.virtual_crates = vec![VirtualCrate {
            id: "m3u:imported".into(),
            name: "Imported".into(),
            source: ImportSource::M3u,
            origin: None,
            playlists: vec![playlist],
        }];
        (library, cache)
    }

    #[test]
    fn bpm_rule_uses_inclusive_bounds_and_half_double_time() {
        let rule = |min, max, half_double| SmartCrateRule::Bpm {
            min,
            max,
            half_double,
        };
        let at = |bpm| analysis_with(Some(bpm), None);

        assert!(evaluate_rule(
            &rule(Some(138.0), Some(142.0), false),
            Some(&at(138.0))
        ));
        assert!(evaluate_rule(
            &rule(Some(138.0), Some(142.0), false),
            Some(&at(142.0))
        ));
        assert!(!evaluate_rule(
            &rule(Some(138.0), Some(142.0), false),
            Some(&at(142.1))
        ));

        assert!(!evaluate_rule(
            &rule(Some(138.0), Some(142.0), false),
            Some(&at(70.0))
        ));
        assert!(evaluate_rule(
            &rule(Some(138.0), Some(142.0), true),
            Some(&at(70.0))
        ));
        assert!(!evaluate_rule(
            &rule(Some(68.0), Some(72.0), false),
            Some(&at(140.0))
        ));
        assert!(evaluate_rule(
            &rule(Some(68.0), Some(72.0), true),
            Some(&at(140.0))
        ));

        assert!(!evaluate_rule(&rule(Some(60.0), Some(180.0), true), None));
        assert!(!evaluate_rule(
            &rule(Some(60.0), Some(180.0), true),
            Some(&TrackAnalysis::default())
        ));
        assert!(!evaluate_rule(&rule(None, None, true), Some(&at(140.0))));
        assert!(!evaluate_rule(
            &rule(Some(f64::NAN), None, true),
            Some(&at(140.0))
        ));

        assert!(evaluate_rule(
            &rule(Some(140.0), None, false),
            Some(&at(150.0))
        ));
        assert!(evaluate_rule(
            &rule(Some(142.0), Some(138.0), false),
            Some(&at(140.0))
        ));
    }

    #[test]
    fn key_rule_normalizes_notation_and_checks_harmonic_compatibility() {
        let track = |key: &str| analysis_with(None, Some(key));
        let exact = SmartCrateRule::Key {
            key: "8A".to_owned(),
            harmonic: false,
        };
        assert!(evaluate_rule(&exact, Some(&track("Am"))));
        assert!(evaluate_rule(
            &SmartCrateRule::Key {
                key: "Am".to_owned(),
                harmonic: false,
            },
            Some(&track("8A"))
        ));
        assert!(!evaluate_rule(&exact, Some(&track("C"))));

        let harmonic = SmartCrateRule::Key {
            key: "8A".to_owned(),
            harmonic: true,
        };
        for compatible in ["8A", "8B", "7A", "9A", "Am", "C"] {
            assert!(
                evaluate_rule(&harmonic, Some(&track(compatible))),
                "8A should harmonically match {compatible}"
            );
        }
        assert!(!evaluate_rule(&harmonic, Some(&track("5B"))));

        assert!(!evaluate_rule(&exact, None));
        assert!(!evaluate_rule(&exact, Some(&analysis_with(None, None))));
        assert!(!evaluate_rule(
            &SmartCrateRule::Key {
                key: "not-a-key".to_owned(),
                harmonic: true,
            },
            Some(&track("8A"))
        ));
    }

    #[test]
    fn genre_and_riddim_tag_rules_match_case_insensitively_across_operators() {
        let track = TrackAnalysis {
            genre: Some("Dub / Roots".to_owned()),
            riddim: Some("Sleng Teng".to_owned()),
            tags: vec!["Roots".to_owned(), "Steppers".to_owned()],
            ..TrackAnalysis::default()
        };
        let genre = |op, value: &str| SmartCrateRule::Genre {
            op,
            value: value.to_owned(),
        };
        let riddim = |op, value: &str| SmartCrateRule::RiddimTag {
            op,
            value: value.to_owned(),
        };

        assert!(evaluate_rule(
            &genre(TextMatchOp::Contains, "roots"),
            Some(&track)
        ));
        assert!(evaluate_rule(
            &genre(TextMatchOp::Equals, "dub / roots"),
            Some(&track)
        ));
        assert!(!evaluate_rule(
            &genre(TextMatchOp::Equals, "dub"),
            Some(&track)
        ));
        assert!(evaluate_rule(
            &genre(TextMatchOp::NotContains, "jungle"),
            Some(&track)
        ));
        assert!(evaluate_rule(
            &genre(TextMatchOp::NotEquals, "dub"),
            Some(&track)
        ));
        assert!(!evaluate_rule(
            &genre(TextMatchOp::NotContains, "ROOTS"),
            Some(&track)
        ));
        assert!(!evaluate_rule(
            &genre(TextMatchOp::NotEquals, "dub / roots"),
            Some(&track)
        ));
        assert!(!evaluate_rule(
            &genre(TextMatchOp::NotContains, "   "),
            Some(&track)
        ));

        assert!(evaluate_rule(
            &riddim(TextMatchOp::Contains, "sleng"),
            Some(&track)
        ));
        assert!(evaluate_rule(
            &riddim(TextMatchOp::Equals, "steppers"),
            Some(&track)
        ));
        assert!(evaluate_rule(
            &riddim(TextMatchOp::NotContains, "digital"),
            Some(&track)
        ));
        assert!(!evaluate_rule(
            &riddim(TextMatchOp::NotContains, "roots"),
            Some(&track)
        ));
        assert!(evaluate_rule(
            &riddim(TextMatchOp::NotEquals, "digital"),
            Some(&track)
        ));
        assert!(!evaluate_rule(
            &riddim(TextMatchOp::Equals, "digital"),
            Some(&track)
        ));
        assert!(!evaluate_rule(
            &riddim(TextMatchOp::Equals, "   "),
            Some(&track)
        ));

        let empty = TrackAnalysis::default();
        assert!(!evaluate_rule(
            &genre(TextMatchOp::Contains, "dub"),
            Some(&empty)
        ));
        assert!(evaluate_rule(
            &genre(TextMatchOp::NotContains, "dub"),
            Some(&empty)
        ));
        assert!(evaluate_rule(
            &genre(TextMatchOp::NotEquals, "dub"),
            Some(&empty)
        ));
        assert!(evaluate_rule(
            &riddim(TextMatchOp::NotContains, "dub"),
            Some(&empty)
        ));
        assert!(evaluate_rule(
            &riddim(TextMatchOp::NotEquals, "dub"),
            Some(&empty)
        ));
    }

    #[test]
    fn smart_crate_engine_composes_filters_and_crud_invalidates_views() {
        let (mut library, cache) = sample_library();
        let alpha_key = path_cache_key(Path::new("Library/Dub/Alpha.flac"));
        let beta_key = path_cache_key(Path::new("Library/Dub/Beta.wav"));
        let delta_key = path_cache_key(Path::new("Imported/Delta.wav"));

        let exact_alpha = SmartCrate {
            id: String::new(),
            name: "Alpha Cuts".into(),
            match_mode: MatchMode::All,
            rules: vec![
                SmartCrateRule::Bpm {
                    min: Some(130.0),
                    max: Some(150.0),
                    half_double: false,
                },
                SmartCrateRule::Key {
                    key: "Am".into(),
                    harmonic: false,
                },
            ],
        };
        assert_eq!(
            evaluate_smart_crate(&library, &cache, &exact_alpha),
            vec![alpha_key.clone(), delta_key.clone()]
        );

        let any_crate = SmartCrate {
            id: String::new(),
            name: "Reggae or Dub".into(),
            match_mode: MatchMode::Any,
            rules: vec![
                SmartCrateRule::Genre {
                    op: TextMatchOp::Equals,
                    value: "reggae".into(),
                },
                SmartCrateRule::Genre {
                    op: TextMatchOp::Contains,
                    value: "dub".into(),
                },
            ],
        };
        assert_eq!(
            evaluate_smart_crate(&library, &cache, &any_crate),
            vec![alpha_key.clone(), beta_key.clone(), delta_key.clone()]
        );

        let empty_crate = SmartCrate {
            id: "empty".into(),
            name: "Empty".into(),
            match_mode: MatchMode::All,
            rules: Vec::new(),
        };
        assert!(!track_matches_smart_crate(
            &empty_crate,
            Some(&analysis_with(Some(140.0), Some("Am")))
        ));
        assert!(evaluate_smart_crate(&library, &cache, &empty_crate).is_empty());
        let any_empty = SmartCrate {
            match_mode: MatchMode::Any,
            ..empty_crate
        };
        assert!(evaluate_smart_crate(&library, &cache, &any_empty).is_empty());

        assert_eq!(make_smart_crate_id("Dub & Roots!!", &[]), "dub-roots");
        assert_eq!(
            make_smart_crate_id("Dub & Roots!!", &["dub-roots"]),
            "dub-roots-2"
        );
        assert_eq!(
            make_smart_crate_id("!!!", &["smart-crate", "smart-crate-2"]),
            "smart-crate-3"
        );

        let alpha_id = library.add_smart_crate(exact_alpha.clone()).unwrap();
        assert_eq!(alpha_id, "alpha-cuts");
        assert!(library.add_smart_crate(exact_alpha).is_err());
        let any_id = library.add_smart_crate(any_crate).unwrap();
        assert_eq!(any_id, "reggae-or-dub");
        let all_cuts = SmartCrate {
            id: String::new(),
            name: "All Cuts".into(),
            match_mode: MatchMode::Any,
            rules: vec![SmartCrateRule::Bpm {
                min: Some(0.0),
                max: Some(300.0),
                half_double: false,
            }],
        };
        assert_eq!(library.add_smart_crate(all_cuts).unwrap(), "all-cuts");
        assert!(
            library
                .add_smart_crate(SmartCrate {
                    id: "all-cuts".into(),
                    name: "Another".into(),
                    match_mode: MatchMode::All,
                    rules: vec![SmartCrateRule::Genre {
                        op: TextMatchOp::Contains,
                        value: "dub".into(),
                    }],
                })
                .is_err(),
            "duplicate explicit IDs are rejected"
        );
        assert_eq!(
            evaluate_smart_crate_counts(&library, &cache),
            vec![
                ("alpha-cuts".to_owned(), 2),
                ("reggae-or-dub".to_owned(), 3),
                ("all-cuts".to_owned(), 4),
            ]
        );

        library.selection = LibrarySidebarSelection::SmartCrate("all-cuts".into());
        let no_deck = None::<PathBuf>;
        let deck_paths = [&no_deck, &no_deck];
        let mut view = LibraryViewCache::default();
        let virtual_delta = LibraryRowId::Virtual {
            crate_id: "m3u:imported".into(),
            playlist: vec![0],
            track: 0,
        };
        library.rebuild_view_cache(
            &cache,
            CrateReference::default(),
            deck_paths,
            KeyNotation::Standard,
            &mut view,
        );
        assert_eq!(view.total_tracks, 4);
        assert_eq!(
            view.rows,
            vec![
                LibraryRowId::Local(0),
                LibraryRowId::Local(1),
                LibraryRowId::Local(2),
                virtual_delta.clone(),
            ]
        );

        library.search_text = "delta".into();
        library.rebuild_view_cache(
            &cache,
            CrateReference::default(),
            deck_paths,
            KeyNotation::Standard,
            &mut view,
        );
        assert_eq!(view.rows, vec![virtual_delta.clone()]);
        assert_eq!(view.total_tracks, 4);
        library.search_text.clear();

        library.key_match_only = true;
        library.rebuild_view_cache(
            &cache,
            CrateReference {
                key: Some(MusicalKey::minor(9)),
                bpm: None,
            },
            deck_paths,
            KeyNotation::Standard,
            &mut view,
        );
        assert_eq!(
            view.rows,
            vec![
                LibraryRowId::Local(0),
                LibraryRowId::Local(1),
                virtual_delta.clone(),
            ],
            "key match keeps Am, relative C major and 8A but drops F#m"
        );
        library.key_match_only = false;

        library.bpm_window_pct = Some(1.0);
        library.rebuild_view_cache(
            &cache,
            CrateReference {
                key: None,
                bpm: Some(174.0),
            },
            deck_paths,
            KeyNotation::Standard,
            &mut view,
        );
        assert_eq!(view.rows, vec![LibraryRowId::Local(2)]);
        assert_eq!(view.total_tracks, 4);
        library.bpm_window_pct = None;

        library.sort_column = LibrarySortColumn::Bpm;
        library.sort_direction = SortDirection::Desc;
        library.rebuild_view_cache(
            &cache,
            CrateReference::default(),
            deck_paths,
            KeyNotation::Standard,
            &mut view,
        );
        assert_eq!(
            view.rows,
            vec![
                LibraryRowId::Local(2),
                LibraryRowId::Local(0),
                virtual_delta,
                LibraryRowId::Local(1),
            ]
        );
        library.sort_column = LibrarySortColumn::Default;
        library.sort_direction = SortDirection::Asc;

        let mut renamed = library.smart_crate("alpha-cuts").unwrap().clone();
        renamed.name = "Alpha Only".into();
        library.update_smart_crate(renamed).unwrap();
        assert_eq!(
            library.smart_crate("alpha-cuts").unwrap().name,
            "Alpha Only"
        );
        let mut collision = library.smart_crate("alpha-cuts").unwrap().clone();
        collision.name = "Reggae or Dub".into();
        assert!(library.update_smart_crate(collision).is_err());
        let mut blank = library.smart_crate("alpha-cuts").unwrap().clone();
        blank.name = "   ".into();
        assert!(library.update_smart_crate(blank).is_err());
        assert!(
            library
                .update_smart_crate(SmartCrate {
                    id: "missing".into(),
                    name: "Missing".into(),
                    match_mode: MatchMode::All,
                    rules: Vec::new(),
                })
                .is_err()
        );

        library.selection = LibrarySidebarSelection::SmartCrate("all-cuts".into());
        assert!(library.remove_smart_crate("all-cuts"));
        assert_eq!(library.selection, LibrarySidebarSelection::AllTracks);
        assert!(!library.remove_smart_crate("all-cuts"));
        assert!(library.smart_crate("all-cuts").is_none());
    }

    #[test]
    fn user_tags_survive_reanalysis_merge() {
        let track_path = PathBuf::from("Library/Dub/tagged.wav");
        let mut cache = TrackAnalysisCache::new();
        let mut tagged = TrackAnalysis::default();
        tagged.set_bpm(140.0, 0.9);
        tagged.set_key(MusicalKey::minor(9), 0.9);
        cache.insert_analysis(track_path.clone(), tagged);
        cache.set_track_tags(
            &track_path,
            Some("Dub / Roots".into()),
            Some("Sleng Teng".into()),
            vec!["Roots".into(), "Heavy".into()],
        );
        cache.merge_analysis(
            track_path.clone(),
            FileFingerprint::default(),
            analysis_with(Some(141.0), Some("Am")),
        );
        let preserved = cache.get(&track_path).unwrap();
        assert_eq!(preserved.bpm, Some(141.0));
        assert_eq!(preserved.genre.as_deref(), Some("Dub / Roots"));
        assert_eq!(preserved.riddim.as_deref(), Some("Sleng Teng"));
        assert_eq!(preserved.tags, vec!["Roots".to_owned(), "Heavy".to_owned()]);
    }
}

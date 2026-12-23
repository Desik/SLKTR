//! `library search`.

use super::catalog::Catalog;
use super::{Context, load};
use crate::cli::SearchArgs;
use crate::error::{CliError, CliResult};
use crate::report::{SearchReport, TrackInfo};
use slktr_core::db::LibrarySnapshot;
use slktr_core::smart_crate::{SmartCrateRule, TextMatchOp, evaluate_rule};
use slktr_core::track_meta::{MusicalKey, TrackAnalysis};
use std::path::Path;

/// The conditions, checked once.
struct Filter {
    words: Vec<String>,
    bpm_min: Option<f64>,
    bpm_max: Option<f64>,
    /// Key and genre use the Smart Crate rules, so they match exactly as in the app.
    rules: Vec<SmartCrateRule>,
    riddim: Option<String>,
    tags: Vec<String>,
}

impl Filter {
    fn new(args: &SearchArgs) -> CliResult<Self> {
        let bpm = |value: Option<f64>, name: &str| match value {
            Some(value) if value.is_nan() || value < 0.0 => {
                Err(CliError::Usage(format!("{name} must be a positive number")))
            }
            value => Ok(value),
        };
        let bpm_min = bpm(args.bpm_min, "--bpm-min")?;
        let bpm_max = bpm(args.bpm_max, "--bpm-max")?;
        if bpm_min.zip(bpm_max).is_some_and(|(min, max)| min > max) {
            return Err(CliError::Usage("--bpm-min is above --bpm-max".into()));
        }
        let mut rules = Vec::new();
        if let Some(key) = &args.key {
            if MusicalKey::parse(key).is_none() {
                return Err(CliError::Usage(format!(
                    "unknown key \"{key}\"; use Am, 8A or 1m notation"
                )));
            }
            rules.push(SmartCrateRule::Key {
                key: key.clone(),
                harmonic: args.harmonic,
            });
        }
        if let Some(genre) = &args.genre {
            rules.push(SmartCrateRule::Genre {
                op: TextMatchOp::Contains,
                value: genre.clone(),
            });
        }
        let fold = |value: &String| value.trim().to_lowercase();
        Ok(Self {
            words: args
                .query
                .iter()
                .flat_map(|query| query.split_whitespace())
                .map(str::to_lowercase)
                .collect(),
            bpm_min,
            bpm_max,
            rules,
            riddim: args.riddim.as_ref().map(fold),
            tags: args.tags.iter().map(fold).collect(),
        })
    }

    fn matches(&self, track: &TrackInfo, analysis: Option<&TrackAnalysis>) -> bool {
        if (self.bpm_min.is_some() || self.bpm_max.is_some())
            && !track.bpm.is_some_and(|bpm| {
                self.bpm_min.is_none_or(|min| bpm >= min)
                    && self.bpm_max.is_none_or(|max| bpm <= max)
            })
        {
            return false;
        }
        if !self.rules.iter().all(|rule| evaluate_rule(rule, analysis)) {
            return false;
        }
        if let Some(needle) = &self.riddim
            && !track.riddim.as_ref().is_some_and(|riddim| {
                !needle.is_empty() && riddim.to_lowercase().contains(needle.as_str())
            })
        {
            return false;
        }
        if !self.tags.iter().all(|wanted| {
            track
                .tags
                .iter()
                .any(|tag| tag.trim().to_lowercase() == *wanted)
        }) {
            return false;
        }
        if self.words.is_empty() {
            return true;
        }
        let file = Path::new(&track.path)
            .file_name()
            .map(|name| name.to_string_lossy());
        let fields: Vec<String> = [
            Some(track.title.as_str()),
            track.artist.as_deref(),
            track.genre.as_deref(),
            track.riddim.as_deref(),
            file.as_deref(),
        ]
        .into_iter()
        .flatten()
        .chain(track.tags.iter().map(String::as_str))
        .map(str::to_lowercase)
        .collect();
        self.words
            .iter()
            .all(|word| fields.iter().any(|field| field.contains(word.as_str())))
    }
}

pub(super) fn run(ctx: &Context, args: &SearchArgs) -> CliResult<SearchReport> {
    let filter = Filter::new(args)?;
    let (_, snapshot) = load(ctx)?;
    Ok(search(&snapshot, &filter, args.limit))
}

fn search(snapshot: &LibrarySnapshot, filter: &Filter, limit: Option<u32>) -> SearchReport {
    let catalog = Catalog::new(snapshot);
    let mut tracks: Vec<(String, TrackInfo)> = catalog
        .members()
        .iter()
        .filter_map(|key| {
            let track = catalog.info(key);
            filter
                .matches(&track, catalog.analysis(key))
                .then(|| (track.title.to_lowercase(), track))
        })
        .collect();
    tracks.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.path_key.cmp(&b.1.path_key)));
    let total = tracks.len();
    let limit = limit.map_or(total, |limit| limit as usize);
    SearchReport {
        total,
        tracks: tracks
            .into_iter()
            .take(limit)
            .map(|(_, track)| track)
            .collect(),
    }
}

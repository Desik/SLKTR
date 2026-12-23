//! `crates` and `smart-crates`.

use super::catalog::Catalog;
use crate::error::{CliError, CliResult};
use crate::report::{
    CrateList, CrateReport, CrateSummary, SmartCrateList, SmartCrateReport, SmartCrateSummary,
};
use slktr_core::db::LibrarySnapshot;
use slktr_core::smart_crate::{evaluate_smart_crate, evaluate_smart_crate_counts};
use slktr_core::track_meta::path_cache_key;

/// Exact name, then a unique name ignoring case.
fn find_name(names: &[&str], wanted: &str, what: &str) -> CliResult<Option<usize>> {
    let lower = wanted.to_lowercase();
    let exact = |name: &str| name == wanted;
    let folded = |name: &str| name.to_lowercase() == lower;
    for matches in [&exact as &dyn Fn(&str) -> bool, &folded] {
        let mut found = (0..names.len()).filter(|&index| matches(names[index]));
        if let Some(index) = found.next() {
            if found.next().is_some() {
                return Err(CliError::Failed(format!(
                    "\"{wanted}\" matches more than one {what}"
                )));
            }
            return Ok(Some(index));
        }
    }
    Ok(None)
}

pub(super) fn list(snapshot: &LibrarySnapshot) -> CrateList {
    CrateList {
        crates: snapshot
            .library
            .custom_crates
            .iter()
            .enumerate()
            .map(|(index, custom)| CrateSummary {
                number: index + 1,
                name: custom.name.clone(),
                tracks: custom.tracks.len(),
            })
            .collect(),
    }
}

pub(super) fn show(snapshot: &LibrarySnapshot, wanted: &str) -> CliResult<CrateReport> {
    let crates = &snapshot.library.custom_crates;
    let names: Vec<&str> = crates.iter().map(|c| c.name.as_str()).collect();
    let index = find_name(&names, wanted, "crate")?.or_else(|| {
        wanted
            .parse::<usize>()
            .ok()
            .and_then(|number| number.checked_sub(1))
    });
    let Some(custom) = index.and_then(|index| crates.get(index)) else {
        return Err(CliError::Failed(format!(
            "no crate \"{wanted}\"; see `slktr-cli crates list`"
        )));
    };
    let catalog = Catalog::new(snapshot);
    Ok(CrateReport {
        name: custom.name.clone(),
        tracks: custom
            .tracks
            .iter()
            .map(|path| catalog.info(&path_cache_key(path)))
            .collect(),
    })
}

pub(super) fn smart_list(snapshot: &LibrarySnapshot) -> SmartCrateList {
    let counts = evaluate_smart_crate_counts(&snapshot.library, &snapshot.analysis);
    SmartCrateList {
        smart_crates: snapshot
            .library
            .smart_crates
            .iter()
            .zip(counts)
            .map(|(smart, (_, tracks))| SmartCrateSummary {
                id: smart.id.clone(),
                name: smart.name.clone(),
                match_mode: smart.match_mode,
                rules: smart.rules.clone(),
                tracks,
            })
            .collect(),
    }
}

pub(super) fn smart_eval(
    snapshot: &LibrarySnapshot,
    wanted: &str,
    limit: Option<u32>,
) -> CliResult<SmartCrateReport> {
    let crates = &snapshot.library.smart_crates;
    let index = match crates.iter().position(|smart| smart.id == wanted) {
        Some(index) => Some(index),
        None => {
            let names: Vec<&str> = crates.iter().map(|c| c.name.as_str()).collect();
            find_name(&names, wanted, "Smart Crate")?
        }
    };
    let Some(smart) = index.and_then(|index| crates.get(index)) else {
        return Err(CliError::Failed(format!(
            "no Smart Crate \"{wanted}\"; see `slktr-cli smart-crates list`"
        )));
    };
    let keys = evaluate_smart_crate(&snapshot.library, &snapshot.analysis, smart);
    let catalog = Catalog::new(snapshot);
    let limit = limit.map_or(keys.len(), |limit| limit as usize);
    Ok(SmartCrateReport {
        id: smart.id.clone(),
        name: smart.name.clone(),
        total: keys.len(),
        tracks: keys
            .iter()
            .take(limit)
            .map(|key| catalog.info(key))
            .collect(),
    })
}

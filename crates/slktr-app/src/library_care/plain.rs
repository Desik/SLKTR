//! Dates and failure reasons as a person would say them.
use slktr_core::i18n::{Text, TextKey, reason, say};
use slktr_core::tooltips::Locale;
use std::cell::RefCell;
use std::time::{Duration, Instant};

const SEE_LOG: TextKey = TextKey::MessageOpenDiagnosticsToSeeTheDetails;

thread_local! {
    /// Today's local date and when it was read. SLKTR can stay open past midnight.
    static TODAY: RefCell<Option<(Instant, String)>> = const { RefCell::new(None) };
}

/// Shortens a local `2026-12-31 14:32` to `today, 14:32` on that day.
pub(crate) fn day_and_time(locale: Locale, saved: &str) -> String {
    TODAY.with_borrow_mut(|today| {
        if today
            .as_ref()
            .is_none_or(|(read, _)| read.elapsed() > Duration::from_secs(30))
        {
            *today = slktr_core::backup::local_now()
                .and_then(|now| Some((Instant::now(), now.split_once(' ')?.0.to_owned())));
        }
        relative_to(locale, saved, today.as_ref().map_or("", |(_, date)| date))
    })
}

/// Such as `4.2 MB`.
pub(crate) fn file_size(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1_000_000.0;
    if megabytes < 1.0 {
        format!("{} KB", bytes.div_ceil(1000))
    } else if megabytes < 1000.0 {
        format!("{megabytes:.1} MB")
    } else {
        format!("{:.1} GB", megabytes / 1000.0)
    }
}

fn relative_to(locale: Locale, saved: &str, today: &str) -> String {
    match saved.split_once(' ') {
        Some((date, time)) if date == today => {
            format!("{}, {time}", TextKey::TimeToday.text(locale))
        }
        _ => saved.to_owned(),
    }
}

/// One plain sentence for an error that may name files, internal steps or system codes.
pub(super) fn plain_reason(error: &str) -> Text {
    // A failed rollback leaves the originals somewhere only this error knows.
    if let Some((_, folder)) = error.split_once("Recovery folder: ") {
        return say::MessageYourOriginalFilesAreIn {
            folder,
            next: SEE_LOG,
        }
        .say();
    }
    if let Some(known) = system_code(error).and_then(system_reason) {
        return known.into();
    }
    let lower = error.to_lowercase();
    if lower.contains("restart slktr") {
        return TextKey::MessageRestartSlktrBeforeYouMakeChanges.into();
    }
    if lower.contains("database is locked") || lower.contains("lock configuration") {
        return TextKey::MessageAnotherProgramIsUsingTheLibrary.into();
    }
    if lower.contains("database or disk is full") {
        return TextKey::MessageTheDriveIsFull.into();
    }
    if [
        "integrity",
        "not a database",
        "malformed",
        "standalone sqlite",
    ]
    .iter()
    .any(|sign| lower.contains(sign))
    {
        return TextKey::MessageTheLibraryFileIsDamagedOr.into();
    }
    // Messages written for people have no "step: cause" chain and name no internals.
    let technical = error.is_empty()
        || error.contains([':', '/', '\\', '_'])
        || lower.contains("sqlite")
        || lower.contains("library.db");
    if technical {
        return SEE_LOG.into();
    }
    let mut letters = error.trim_end_matches('.').chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    reason(&format!("{}.", first.chain(letters).collect::<String>()))
}

fn system_code(error: &str) -> Option<i32> {
    let (_, code) = error.rsplit_once("(os error ")?;
    code.split_once(')')?.0.parse().ok()
}

fn system_reason(code: i32) -> Option<TextKey> {
    Some(match (cfg!(windows), code) {
        (true, 2 | 3) | (false, 2) => TextKey::MessageAFileOrFolderCouldNot,
        (true, 5) | (false, 1 | 13) => TextKey::MessageSlktrIsNotAllowedToUse,
        (true, 19) | (false, 30) => TextKey::MessageTheDriveIsWriteProtected,
        (true, 21) => TextKey::MessageTheDriveIsNotReady,
        (true, 32 | 33) | (false, 16) => TextKey::MessageAnotherProgramIsUsingTheFile,
        (true, 39 | 112) | (false, 28) => TextKey::MessageTheDriveIsFull,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_failures_read_plainly() {
        assert_eq!(
            relative_to(Locale::En, "2026-12-31 14:32", "2026-12-31"),
            "today, 14:32"
        );
        assert_eq!(
            relative_to(Locale::En, "2026-12-30 23:59", "2026-12-31"),
            "2026-12-30 23:59"
        );
        assert_eq!(relative_to(Locale::En, "", ""), "");
        let now = slktr_core::backup::local_now().unwrap();
        assert_eq!(
            day_and_time(Locale::En, &now),
            format!("today, {}", &now[11..])
        );

        #[cfg(windows)]
        assert_eq!(
            plain_reason("create backup destination: The device is not ready. (os error 21)").en(),
            "The drive is not ready."
        );
        for (error, shown) in [
            (
                "wait for the current library job to finish",
                "Wait for the current library job to finish.",
            ),
            (
                "Some audio files could not be read.",
                "Some audio files could not be read.",
            ),
            (
                "Could not reload settings. Restart SLKTR: bad json",
                "Restart SLKTR before you make changes.",
            ),
            (
                "Backup database failed its integrity check: CHECK constraint failed in tracks",
                "The library file is damaged or is not from SLKTR.",
            ),
            (
                "lock configuration for backup or restore: held",
                "Another program is using the library. Close it and try again.",
            ),
            (
                "prepare snapshot: odd (os error 9999)",
                SEE_LOG.text(Locale::En),
            ),
            ("Unexpected size for C:\\x", SEE_LOG.text(Locale::En)),
            ("", SEE_LOG.text(Locale::En)),
        ] {
            assert_eq!(plain_reason(error).en(), shown, "{error}");
        }
        let rollback =
            plain_reason("disk. Rollback failed: x (os error 5). Recovery folder: C:\\keep");
        assert!(
            rollback
                .en()
                .starts_with("Your original files are in C:\\keep.")
        );
    }
}

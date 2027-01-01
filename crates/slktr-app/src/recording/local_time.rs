//! The user's clock time. Rust's standard library only knows UTC, so the system says how far off
//! the local time is.

use slktr_core::i18n::TextKey;
use slktr_core::tooltips::Locale;
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const UNKNOWN: i32 = i32::MIN;
/// Minutes ahead of UTC.
static OFFSET: AtomicI32 = AtomicI32::new(UNKNOWN);

/// Asks the system on another thread. Summer time can start while SLKTR runs, so ask again for
/// each take.
pub(crate) fn refresh() {
    if cfg!(test) || rune::is_headless() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("local-time".into())
        .spawn(|| {
            if let Some(minutes) = read_offset() {
                OFFSET.store(minutes, Ordering::Relaxed);
            }
        });
}

#[cfg(any(debug_assertions, test))]
pub(crate) fn stage(minutes: i32) {
    OFFSET.store(minutes, Ordering::Relaxed);
}

#[cfg(windows)]
fn read_offset() -> Option<i32> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new("reg")
        .args([
            "query",
            r"HKLM\SYSTEM\CurrentControlSet\Control\TimeZoneInformation",
            "/v",
            "ActiveTimeBias",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    windows_offset(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(not(windows))]
fn read_offset() -> Option<i32> {
    let output = Command::new("date").arg("+%z").output().ok()?;
    unix_offset(&String::from_utf8_lossy(&output.stdout))
}

/// `ActiveTimeBias REG_DWORD 0xffffffc4`: minutes behind UTC, signed.
#[cfg(any(windows, test))]
fn windows_offset(text: &str) -> Option<i32> {
    let (_, digits) = text.rsplit_once("0x")?;
    let bias = u32::from_str_radix(digits.trim(), 16).ok()? as i32;
    checked(bias.checked_neg()?)
}

/// `+0530`
#[cfg(any(not(windows), test))]
fn unix_offset(text: &str) -> Option<i32> {
    let text = text.trim();
    let sign = match text.get(..1)? {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let number: i32 = text.get(1..5)?.parse().ok()?;
    checked(sign * (number / 100 * 60 + number % 100))
}

fn checked(minutes: i32) -> Option<i32> {
    (minutes.abs() <= 16 * 60).then_some(minutes)
}

/// Days since 1970 and minutes of that day, on the user's clock.
fn local(unix: u64) -> Option<(i64, i64)> {
    let offset = OFFSET.load(Ordering::Relaxed);
    if unix == 0 || offset == UNKNOWN {
        return None;
    }
    let minutes = i64::try_from(unix / 60).ok()? + i64::from(offset);
    Some((minutes.div_euclid(24 * 60), minutes.rem_euclid(24 * 60)))
}

/// Year, month and day in the Gregorian calendar.
fn date(days: i64) -> (i64, i64, i64) {
    // Years that start in March put the leap day at the end.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + i64::from(month <= 2), month, day)
}

/// `2026-12-31 22-10`, for a file name.
pub(super) fn file_stamp(unix: u64) -> Option<String> {
    let (days, minutes) = local(unix)?;
    let (year, month, day) = date(days);
    let (hour, minute) = (minutes / 60, minutes % 60);
    Some(format!("{year}-{month:02}-{day:02} {hour:02}-{minute:02}"))
}

/// `2026-12-31 22:10`
pub(crate) fn stamp(unix: u64) -> Option<String> {
    let (days, minutes) = local(unix)?;
    let (year, month, day) = date(days);
    let (hour, minute) = (minutes / 60, minutes % 60);
    Some(format!("{year}-{month:02}-{day:02} {hour:02}:{minute:02}"))
}

/// `today, 22:10`
pub(crate) fn spoken(locale: Locale, unix: u64) -> Option<String> {
    let (days, minutes) = local(unix)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let today = local(now).map(|(days, _)| days);
    let day = if today == Some(days) {
        TextKey::TimeToday.text(locale).to_owned()
    } else if today == Some(days + 1) {
        TextKey::TimeYesterday.text(locale).to_owned()
    } else {
        let (year, month, day) = date(days);
        format!("{year}-{month:02}-{day:02}")
    };
    Some(format!("{day}, {:02}:{:02}", minutes / 60, minutes % 60))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_and_dates_are_read_correctly() {
        let reg = "    ActiveTimeBias    REG_DWORD    0xffffffc4\r\n\r\n";
        assert_eq!(windows_offset(reg), Some(60));
        assert_eq!(windows_offset("ActiveTimeBias REG_DWORD 0x12c"), Some(-300));
        assert_eq!(windows_offset("ERROR"), None);
        assert_eq!(unix_offset("-0330\n"), Some(-210));
        assert_eq!(unix_offset("+0530"), Some(330));
        assert_eq!(unix_offset("UTC"), None);
        for (days, wanted) in [
            (0, (1970, 1, 1)),
            (11_016, (2000, 2, 29)),
            (11_017, (2000, 3, 1)),
            (20_818, (2026, 12, 31)),
            (20_819, (2027, 1, 1)),
        ] {
            assert_eq!(date(days), wanted);
        }
    }
}

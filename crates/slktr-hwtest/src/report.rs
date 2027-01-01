//! The report a DJ can share. Built from known fields only, never from free text of SLKTR.

use crate::catalog;
use crate::model::{AnsweredBy, Audience, Gear, Outcome, ResultRecord, utc_text};

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// e.g. `equipment-report-2026-12-28.txt`.
    pub file_name: String,
    pub text: String,
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// `2026-12-28` becomes `December 28, 2026`. Other text is returned as it is.
fn long_date(text: &str) -> String {
    let date = text.trim();
    let date = date.get(..10).unwrap_or(date);
    let parts: Vec<&str> = date.split('-').collect();
    if parts.len() == 3
        && let (Ok(month), Ok(day)) = (parts[1].parse::<usize>(), parts[2].parse::<u32>())
        && (1..=12).contains(&month)
        && parts[0].chars().all(|c| c.is_ascii_digit())
    {
        return format!("{} {day}, {}", MONTHS[month - 1], parts[0]);
    }
    text.trim().to_owned()
}

fn audience_visible(audience: Audience) -> bool {
    match audience {
        Audience::Everyone => true,
        Audience::Windows => cfg!(windows),
        Audience::Mac => cfg!(target_os = "macos"),
        Audience::Linux => cfg!(target_os = "linux"),
        Audience::Developer => false,
    }
}

fn outcome_label(outcome: Outcome) -> Option<&'static str> {
    match outcome {
        Outcome::Failed => Some("FAILED"),
        Outcome::NotSure => Some("NOT SURE"),
        Outcome::Passed => Some("PASSED"),
        Outcome::NotTested => None,
    }
}

fn outcome_rank(outcome: Outcome) -> u8 {
    match outcome {
        Outcome::Failed => 0,
        Outcome::NotSure => 1,
        Outcome::Passed => 2,
        Outcome::NotTested => 3,
    }
}

fn newest_per_test(results: &[ResultRecord]) -> Vec<&ResultRecord> {
    let mut newest: Vec<&ResultRecord> = Vec::new();
    for result in results {
        match newest
            .iter_mut()
            .find(|existing| existing.id.eq_ignore_ascii_case(&result.id))
        {
            Some(slot) => {
                if result.finished >= slot.finished {
                    *slot = result;
                }
            }
            None => newest.push(result),
        }
    }
    newest.sort_by(|a, b| {
        (
            outcome_rank(a.outcome),
            a.finished.as_str(),
            a.id.to_ascii_lowercase(),
        )
            .cmp(&(
                outcome_rank(b.outcome),
                b.finished.as_str(),
                b.id.to_ascii_lowercase(),
            ))
    });
    newest
}

fn not_tested_titles(newest: &[&ResultRecord]) -> Vec<&'static str> {
    let done: Vec<&str> = newest
        .iter()
        .filter(|result| result.outcome != Outcome::NotTested)
        .map(|result| result.id.as_str())
        .collect();
    catalog::TESTS
        .iter()
        .filter(|test| audience_visible(test.audience))
        .filter(|test| !done.iter().any(|id| id.eq_ignore_ascii_case(test.id)))
        .map(|test| test.title.en())
        .collect()
}

/// Removes control characters. Newlines and tabs in a note become single spaces so the note
/// stays on one line; the typed words stay as they are.
fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if matches!(c, '\n' | '\r' | '\t') {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if c.is_control() {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
    }
    out.trim().to_owned()
}

fn attribution(by: AnsweredBy) -> Option<&'static str> {
    match by {
        AnsweredBy::Person => Some("answered by the person at the computer"),
        AnsweredBy::PersonThroughAssistant => Some("answered by the person through an assistant"),
        AnsweredBy::Assistant => Some("answered by an assistant, not the person"),
        AnsweredBy::Slktr => None,
    }
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

struct Secrets {
    homes: Vec<String>,
    users: Vec<String>,
}

fn push_unique_ci(list: &mut Vec<String>, value: String) {
    if !list
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&value))
    {
        list.push(value);
    }
}

fn collect_secrets() -> Secrets {
    let mut homes = Vec::new();
    if let Some(home) = env_value("USERPROFILE") {
        push_unique_ci(&mut homes, home);
    }
    if let Some(home) = env_value("HOME") {
        push_unique_ci(&mut homes, home);
    }
    if let (Some(drive), Some(path)) = (env_value("HOMEDRIVE"), env_value("HOMEPATH")) {
        push_unique_ci(&mut homes, format!("{drive}{path}"));
    }
    homes.retain(|home| {
        let trimmed = home.trim_end_matches(['\\', '/']);
        trimmed.chars().count() >= 3 && home.chars().any(|c| c.is_alphanumeric())
    });
    homes.sort_by_key(|home| std::cmp::Reverse(home.chars().count()));

    let mut users = Vec::new();
    for variable in ["USERNAME", "USER", "LOGNAME"] {
        if let Some(user) = env_value(variable)
            && user.chars().count() >= 3
            && user.chars().any(|c| c.is_alphabetic())
        {
            push_unique_ci(&mut users, user);
        }
    }
    if users.is_empty() {
        for home in &homes {
            if let Some(name) = std::path::Path::new(home)
                .file_name()
                .and_then(|name| name.to_str())
                && name.chars().count() >= 3
                && name.chars().any(|c| c.is_alphabetic())
                && !matches!(name.to_ascii_lowercase().as_str(), "users" | "home")
            {
                push_unique_ci(&mut users, name.to_owned());
            }
        }
    }
    users.sort_by_key(|user| std::cmp::Reverse(user.chars().count()));
    Secrets { homes, users }
}

fn chars_eq_ci(a: char, b: char) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

fn replace_ci(text: &str, needle: &str, replacement: &str, swallow_separator: bool) -> String {
    let haystack: Vec<char> = text.chars().collect();
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < haystack.len() {
        let fits = index + needle.len() <= haystack.len();
        if fits
            && (0..needle.len()).all(|offset| chars_eq_ci(haystack[index + offset], needle[offset]))
        {
            out.push_str(replacement);
            index += needle.len();
            if swallow_separator && index < haystack.len() && matches!(haystack[index], '/' | '\\')
            {
                index += 1;
            }
        } else {
            out.push(haystack[index]);
            index += 1;
        }
    }
    out
}

fn home_variants(home: &str) -> Vec<String> {
    let trimmed = home.trim_end_matches(['\\', '/']);
    let mut variants = vec![trimmed.to_owned()];
    if trimmed.contains('\\') {
        push_unique_ci(&mut variants, trimmed.replace('\\', "/"));
    }
    if trimmed.contains('/') {
        push_unique_ci(&mut variants, trimmed.replace('/', "\\"));
    }
    variants.sort_by_key(|variant| std::cmp::Reverse(variant.chars().count()));
    variants
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn replace_whole_word_ci(text: &str, word: &str, replacement: &str) -> String {
    let haystack: Vec<char> = text.chars().collect();
    let needle: Vec<char> = word.chars().collect();
    if needle.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < haystack.len() {
        let fits = index + needle.len() <= haystack.len();
        let matches = fits
            && (0..needle.len())
                .all(|offset| chars_eq_ci(haystack[index + offset], needle[offset]));
        if matches {
            let before_ok = index == 0 || !is_word_char(haystack[index - 1]);
            let after_ok = index + needle.len() == haystack.len()
                || !is_word_char(haystack[index + needle.len()]);
            if before_ok && after_ok {
                out.push_str(replacement);
                index += needle.len();
                continue;
            }
        }
        out.push(haystack[index]);
        index += 1;
    }
    out
}

fn is_path_delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '<' | '>' | '|' | ')' | ']' | '}' | ',' | ';' | '?' | '*'
        )
}

fn path_boundary_before(chars: &[char], index: usize) -> bool {
    index == 0 || {
        let previous = chars[index - 1];
        !(previous.is_alphanumeric() || previous == '_' || previous == '/' || previous == '\\')
    }
}

fn match_absolute_path(chars: &[char], start: usize) -> Option<usize> {
    let len = chars.len();
    let is_drive = start + 2 < len
        && chars[start].is_ascii_alphabetic()
        && chars[start + 1] == ':'
        && matches!(chars[start + 2], '\\' | '/');
    let is_unc = start + 2 < len
        && chars[start] == '\\'
        && chars[start + 1] == '\\'
        && !is_path_delimiter(chars[start + 2])
        && chars[start + 2] != '\\';
    let is_unix = chars[start] == '/'
        && start + 1 < len
        && !is_path_delimiter(chars[start + 1])
        && chars[start + 1] != '/';
    if !is_drive && !is_unc && !is_unix {
        return None;
    }
    let word_end = |from: usize| {
        (from..len)
            .find(|&at| is_path_delimiter(chars[at]))
            .unwrap_or(len)
    };
    let ends_a_file = |from: usize, to: usize| {
        chars[from..to]
            .iter()
            .rposition(|&c| c == '.')
            .map(|dot| &chars[from + dot + 1..to])
            .is_some_and(|text| {
                (2..=5).contains(&text.len()) && text.iter().all(|c| c.is_ascii_alphanumeric())
            })
    };
    let mut end = word_end(start);
    // Folder and file names can hold spaces, as in `C:\My Music\My Song.mp3`. Go on to the last
    // separator, then to the end of the file name. Losing words of a note beats leaking a title.
    let is_deep_unix = is_unix && chars[start..end].iter().filter(|&&c| c == '/').count() > 1;
    if (is_drive || is_unc || is_deep_unix) && !ends_a_file(start, end) {
        let line_end = (start..len).find(|&at| chars[at] == '"').unwrap_or(len);
        let mut from = end;
        if let Some(last) = (end..line_end)
            .rev()
            .find(|&at| matches!(chars[at], '\\' | '/'))
        {
            end = word_end(last);
            from = last;
        }
        while from < line_end {
            let to = word_end(from + 1).min(line_end);
            if ends_a_file(from, to) {
                end = to;
                break;
            }
            from = to;
        }
    }
    // A bare drive root like `C:\` still counts; a lone slash does not.
    if end > start + 1 { Some(end) } else { None }
}

fn replace_absolute_paths(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if path_boundary_before(&chars, index)
            && let Some(end) = match_absolute_path(&chars, index)
        {
            out.push_str("[path]");
            index = end;
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn match_ipv4(chars: &[char], start: usize) -> Option<usize> {
    let mut index = start;
    for part in 0..4 {
        let begin = index;
        let mut value = 0u32;
        while index < chars.len() && chars[index].is_ascii_digit() && index - begin < 3 {
            value = value * 10 + u32::from(chars[index] as u8 - b'0');
            index += 1;
        }
        if index == begin || value > 255 {
            return None;
        }
        if index < chars.len() && chars[index].is_ascii_digit() {
            return None;
        }
        if part < 3 {
            if index >= chars.len() || chars[index] != '.' {
                return None;
            }
            index += 1;
        }
    }
    Some(index)
}

fn replace_ipv4(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        let boundary_before =
            index == 0 || !(chars[index - 1].is_ascii_digit() || chars[index - 1] == '.');
        if boundary_before
            && chars[index].is_ascii_digit()
            && let Some(end) = match_ipv4(&chars, index)
        {
            let boundary_after =
                end == chars.len() || !(chars[end].is_ascii_digit() || chars[end] == '.');
            if boundary_after {
                out.push_str("[address]");
                index = end;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn looks_like_ipv6(token: &str) -> bool {
    if !token.contains(':') || !token.chars().all(|c| c.is_ascii_hexdigit() || c == ':') {
        return false;
    }
    let colons = token.chars().filter(|c| *c == ':').count();
    if colons < 2 {
        return false;
    }
    if (token.starts_with(':') && !token.starts_with("::"))
        || (token.ends_with(':') && !token.ends_with("::"))
    {
        return false;
    }
    let double_colons = token.matches("::").count();
    if double_colons > 1 {
        return false;
    }
    let has_hex_letter = token.chars().any(|c| c.is_ascii_alphabetic());
    // Times such as 21:40:00 have no `::`, no hex letters and too few colons.
    if !(double_colons == 1 || colons >= 3 || has_hex_letter) {
        return false;
    }
    let groups: Vec<&str> = if let Some(position) = token.find("::") {
        token[..position]
            .split(':')
            .chain(token[position + 2..].split(':'))
            .filter(|group| !group.is_empty())
            .collect()
    } else {
        token.split(':').collect()
    };
    if groups.is_empty()
        || groups
            .iter()
            .any(|group| group.is_empty() || group.len() > 4)
    {
        return false;
    }
    let count = groups.len();
    if double_colons == 1 {
        count <= 7
    } else {
        count == 8
    }
}

fn replace_ipv6(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index].is_ascii_hexdigit() || chars[index] == ':' {
            let start = index;
            while index < chars.len() && (chars[index].is_ascii_hexdigit() || chars[index] == ':') {
                index += 1;
            }
            let token: String = chars[start..index].iter().collect();
            if looks_like_ipv6(&token) {
                out.push_str("[address]");
            } else {
                out.push_str(&token);
            }
        } else {
            out.push(chars[index]);
            index += 1;
        }
    }
    out
}

fn scrub_line(line: &str, secrets: &Secrets) -> String {
    let mut text = line.to_owned();
    // Whole paths first: what follows the home folder is private too.
    text = replace_absolute_paths(&text);
    for home in &secrets.homes {
        for variant in home_variants(home) {
            text = replace_ci(&text, &variant, "[home]", true);
        }
    }
    text = replace_ipv4(&text);
    text = replace_ipv6(&text);
    for user in &secrets.users {
        text = replace_whole_word_ci(&text, user, "[user]");
    }
    text
}

/// Drops signs that could drive a terminal or reorder the line. Letters of every language stay:
/// notes and device names are often not English.
fn printable(line: &str) -> String {
    line.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// The newest result of each test in `results`, failures first.
pub fn build_report(results: &[ResultRecord], gear: &Gear, now_ms: u64) -> Report {
    let unix = now_ms / 1_000;
    let stamp = utc_text(unix);
    let file_name = format!("equipment-report-{}.txt", stamp.get(..10).unwrap_or(""));
    let newest = newest_per_test(results);
    let raw_not_tested = not_tested_titles(&newest);

    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("SLKTR equipment test, {} (UTC)", long_date(&stamp)));
    let version_index = lines.len();
    let version = gear.slktr_version.trim();
    let mut version_line = if version.is_empty() {
        "SLKTR".to_owned()
    } else {
        format!("SLKTR {version}")
    };
    if let Some(built) = gear
        .slktr_built
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let built_text = if built.to_ascii_lowercase().contains("utc") {
            built.to_owned()
        } else if built.len() >= 16 && built.as_bytes().get(10) == Some(&b' ') {
            let (date, time) = built.split_at(10);
            format!("{} at {} UTC", long_date(date), time.trim())
        } else if built.len() >= 10 && built.as_bytes().get(4) == Some(&b'-') {
            format!("{} UTC", long_date(built))
        } else {
            format!("{built} UTC")
        };
        version_line.push_str(&format!(", built {built_text}"));
    }
    lines.push(version_line);

    let system = gear.system.trim();
    if !system.is_empty() {
        lines.push(system.to_owned());
    }
    let output_name = gear
        .output
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let output_kind = gear
        .output_kind
        .as_deref()
        .map(str::trim)
        .filter(|kind| !kind.is_empty());
    if output_name.is_some()
        || output_kind.is_some()
        || gear.sample_rate.is_some()
        || gear.buffer_frames.is_some()
    {
        let name = output_name.unwrap_or("System Default");
        let mut line = format!("Output: {name}");
        if let Some(kind) = output_kind
            && !kind.eq_ignore_ascii_case(name)
        {
            line.push_str(&format!(" ({kind})"));
        }
        if let Some(rate) = gear.sample_rate {
            line.push_str(&format!(", {rate} Hz"));
        }
        if let Some(frames) = gear.buffer_frames {
            line.push_str(&format!(", {frames} frames"));
        }
        lines.push(line);
    }
    if let Some(headphones) = gear
        .headphones
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        lines.push(format!("Headphones: {headphones}"));
    }
    if let Some(controller) = gear
        .controller
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        lines.push(format!("Controller: {controller}"));
    }
    let inputs: Vec<&str> = gear
        .deck_inputs
        .iter()
        .map(|input| input.trim())
        .filter(|input| !input.is_empty())
        .collect();
    if !inputs.is_empty() {
        lines.push(format!("Deck inputs: {}", inputs.join(", ")));
    }
    for (key, value) in &gear.told {
        // Only names, such as the turntable or needle. A plain yes says nothing here.
        if matches!(value.trim(), "yes" | "no") {
            continue;
        }
        let label = key.replace('_', " ");
        let mut chars = label.chars();
        let label = match chars.next() {
            Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
            None => label,
        };
        lines.push(format!("{label}: {}", value.trim()));
    }
    lines.push(String::new());

    for result in &newest {
        let Some(label) = outcome_label(result.outcome) else {
            continue;
        };
        let title = catalog::find(&result.id)
            .map(|test| test.title.en().to_owned())
            .unwrap_or_else(|| result.id.clone());
        lines.push(format!("{label}  {}", clean_text(&title)));
        let finished = clean_text(&result.finished);
        if !finished.is_empty() {
            if finished.to_ascii_lowercase().contains("utc") {
                lines.push(format!("  Finished: {finished}"));
            } else {
                lines.push(format!("  Finished: {finished} UTC"));
            }
        }
        for step in &result.steps {
            let finding = clean_text(&step.finding);
            let by = attribution(step.answered_by);
            match (finding.is_empty(), by) {
                (false, Some(by)) => lines.push(format!("  {finding} ({by})")),
                (false, None) => lines.push(format!("  {finding}")),
                (true, Some(by)) => lines.push(format!("  ({by})")),
                (true, None) => {}
            }
        }
        if let Some(note) = result.note.as_deref() {
            let note = clean_text(note);
            if !note.is_empty() {
                lines.push(format!("  Note: {note}"));
            }
        }
        lines.push(String::new());
    }

    if !raw_not_tested.is_empty() {
        lines.push("NOT TESTED".to_owned());
        for title in raw_not_tested {
            lines.push(format!("  {}", clean_text(title)));
        }
        lines.push(String::new());
    }

    lines.push(
        "This report has no track names, folders, user name or network addresses.".to_owned(),
    );
    lines.push("Read your notes before you share it.".to_owned());
    lines.push(format!("Saved as: {file_name} in SLKTR's settings folder."));

    let secrets = collect_secrets();
    let final_lines: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let checked = if index == version_index {
                line.clone()
            } else {
                scrub_line(line, &secrets)
            };
            printable(&checked)
        })
        .collect();
    let mut text = final_lines.join("\n");
    text.push('\n');
    Report { file_name, text }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StepRecord;
    use std::collections::BTreeMap;

    fn step(finding: &str, by: AnsweredBy) -> StepRecord {
        StepRecord {
            step: 0,
            outcome: Outcome::Passed,
            finding: finding.to_owned(),
            answered_by: by,
            attempts: 1,
            measured: BTreeMap::new(),
        }
    }

    fn gear() -> Gear {
        Gear {
            slktr_version: "0.2.2".into(),
            slktr_built: Some("2026-12-28 19:12".into()),
            system: "Windows".into(),
            output: Some("Studio Interface".into()),
            output_kind: Some("ASIO".into()),
            sample_rate: Some(48_000),
            buffer_frames: Some(256),
            headphones: Some("Studio Interface, channels 3/4".into()),
            controller: Some("RP-8000 MK2".into()),
            deck_inputs: vec!["Turntable In".into()],
            told: BTreeMap::new(),
        }
    }

    fn record(
        id: &str,
        outcome: Outcome,
        finished: &str,
        steps: Vec<StepRecord>,
        note: Option<&str>,
    ) -> ResultRecord {
        ResultRecord {
            id: id.to_owned(),
            outcome,
            finished: finished.to_owned(),
            gear: gear(),
            steps,
            note: note.map(str::to_owned),
        }
    }

    #[test]
    fn report_orders_the_newest_result_each_test_and_names_who_answered() {
        let results = vec![
            record(
                "A1",
                Outcome::Failed,
                "2026-12-28 20:00",
                vec![step("Older failure", AnsweredBy::Slktr)],
                None,
            ),
            record(
                "A3",
                Outcome::Failed,
                "2026-12-28 21:10",
                vec![
                    step(
                        "The interface came back, but Deck A did not follow the record again within 45 seconds.",
                        AnsweredBy::Slktr,
                    ),
                    step("No click heard", AnsweredBy::Person),
                    step("It looked fine", AnsweredBy::Assistant),
                    step(
                        "Saw it through an assistant",
                        AnsweredBy::PersonThroughAssistant,
                    ),
                ],
                None,
            ),
            record(
                "A4",
                Outcome::NotSure,
                "2026-12-28 21:20",
                vec![step("Could not tell", AnsweredBy::Person)],
                None,
            ),
            record(
                "A1",
                Outcome::Passed,
                "2026-12-28 21:30",
                vec![step("No click heard", AnsweredBy::Person)],
                None,
            ),
        ];
        let now = 1_798_502_340_000u64; // 2026-12-28 23:59 UTC
        let report = build_report(&results, &gear(), now);
        assert_eq!(report.file_name, "equipment-report-2026-12-28.txt");
        let text = &report.text;
        assert!(text.is_ascii(), "{text}");
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'), "{text}");
        assert!(
            text.contains("SLKTR equipment test, December 28, 2026 (UTC)"),
            "{text}"
        );
        assert!(
            text.contains("SLKTR 0.2.2, built December 28, 2026 at 19:12 UTC"),
            "{text}"
        );
        assert!(
            text.contains("Output: Studio Interface (ASIO), 48000 Hz, 256 frames"),
            "{text}"
        );
        assert!(
            text.contains("(answered by the person at the computer)"),
            "{text}"
        );
        assert!(
            text.contains("(answered by an assistant, not the person)"),
            "{text}"
        );
        assert!(
            text.contains("(answered by the person through an assistant)"),
            "{text}"
        );
        // The newest result for A1 is the pass; the older failure is gone.
        assert!(!text.contains("Older failure"), "{text}");
        assert_eq!(text.matches("\nFAILED  ").count(), 1, "{text}");
        assert_eq!(text.matches("\nNOT SURE  ").count(), 1, "{text}");
        assert_eq!(text.matches("\nPASSED  ").count(), 1, "{text}");
        let failed = text.find("\nFAILED  ").unwrap();
        let not_sure = text.find("\nNOT SURE  ").unwrap();
        let passed = text.find("\nPASSED  ").unwrap();
        assert!(failed < not_sure && not_sure < passed, "{text}");
        assert!(text.contains("Finished: 2026-12-28 21:10 UTC"), "{text}");
        assert!(
            text.contains("Saved as: equipment-report-2026-12-28.txt"),
            "{text}"
        );
        if catalog::TESTS
            .iter()
            .any(|test| audience_visible(test.audience) && !matches!(test.id, "A1" | "A3" | "A4"))
        {
            assert!(text.contains("NOT TESTED"), "{text}");
        }
    }

    #[test]
    fn report_hides_private_values_and_keeps_ordinary_text() {
        // Report keeps the note as typed without controls and hides private values.
        {
            let home = env_value("USERPROFILE").or_else(|| env_value("HOME"));
            let user = env_value("USERNAME")
                .or_else(|| env_value("USER"))
                .or_else(|| env_value("LOGNAME"));
            let mut note = String::from(
                "it worked after I set the deck to INT and back to ABS\x07\r\nsecond line\twith tab and \x1b[31mcolour\x1b[0m",
            );
            let ipv4 = "192.168.10.77";
            let ipv6 = "2001:db8::5eed";
            let win_path = r"C:\PrivateSets\secret\track.wav";
            let unix_path = "/srv/private/music/set.wav";
            note.push_str(&format!(
                " at {ipv4} and {ipv6} in {win_path} and {unix_path}"
            ));
            let planted_home;
            let planted_user;
            match &home {
                Some(home) => {
                    planted_home = format!("home-{home}-end");
                    note.push_str(&format!(" and {planted_home}"));
                }
                None => planted_home = String::new(),
            }
            match &user {
                Some(user) if user.chars().count() >= 3 => {
                    planted_user = format!("account-{user}-end");
                    note.push_str(&format!(" and {planted_user}"));
                }
                _ => planted_user = String::new(),
            }
            let results = vec![record(
                "A3",
                Outcome::Failed,
                "2026-12-28 21:10",
                vec![step("No click heard", AnsweredBy::Person)],
                Some(&note),
            )];
            let mut gear = gear();
            gear.told.insert("turntable".into(), "RP-8000 MK2".into());
            gear.told.insert("splitter_cable".into(), "yes".into());
            let report = build_report(&results, &gear, 1_798_502_340_000);
            let text = &report.text;
            assert!(text.is_ascii(), "{text}");
            assert!(
                !text.chars().any(|c| c.is_control() && c != '\n'),
                "{text:?}"
            );
            assert!(
            text.contains(
                "Note: it worked after I set the deck to INT and back to ABS second line with tab and [31mcolour[0m at"
            ),
            "{text}"
        );
            assert!(text.contains("Turntable: RP-8000 MK2"), "{text}");
            assert!(!text.contains("Splitter cable:"), "{text}");
            assert!(!text.contains(ipv4), "{text}");
            assert!(!text.contains(ipv6), "{text}");
            assert!(!text.contains(win_path), "{text}");
            assert!(!text.contains(unix_path), "{text}");
            assert!(!text.contains("PrivateSets"), "{text}");
            assert!(text.contains("[address]"), "{text}");
            assert!(text.contains("[path]"), "{text}");
            if !planted_home.is_empty() {
                assert!(!text.contains(&planted_home), "{text}");
            }
            if !planted_user.is_empty() {
                assert!(
                    !text
                        .to_ascii_lowercase()
                        .contains(&planted_user.to_ascii_lowercase()),
                    "{text}"
                );
                assert!(text.contains("[user]"), "{text}");
            }
        }
        // Version line is not rewritten.
        {
            let mut gear = gear();
            let user = env_value("USERNAME").or_else(|| env_value("USER"));
            // A version never contains private text in real use; the guard must still leave it whole.
            if let Some(user) = user.filter(|user| user.chars().count() >= 3) {
                gear.slktr_version = format!("0.2.2-{user}");
                let report = build_report(&[], &gear, 1_798_502_340_000);
                assert!(
                    report.text.contains(&format!("SLKTR 0.2.2-{user}, built")),
                    "{}",
                    report.text
                );
            } else {
                let report = build_report(&[], &gear, 1_798_502_340_000);
                assert!(
                    report.text.contains("SLKTR 0.2.2, built"),
                    "{}",
                    report.text
                );
            }
        }
        // Scrubbing keeps times and ordinary numbers.
        {
            let secrets = Secrets {
                homes: Vec::new(),
                users: Vec::new(),
            };
            assert_eq!(scrub_line("at 21:40 UTC", &secrets), "at 21:40 UTC");
            assert_eq!(
                scrub_line("version 0.2.2 on 2026-12-28", &secrets),
                "version 0.2.2 on 2026-12-28"
            );
            assert_eq!(
                scrub_line("range 40.0 to 60.0 and 1.2.3", &secrets),
                "range 40.0 to 60.0 and 1.2.3"
            );
            assert_eq!(
                scrub_line("host 127.0.0.1:9876 and 2001:db8::1", &secrets),
                "host [address]:9876 and [address]"
            );
            assert_eq!(
                scrub_line("open C:\\Music\\set.wav or /home/dj/set.wav", &secrets),
                "open [path] or [path]"
            );
            assert_eq!(
                scrub_line(
                    "a click in C:\\My Music\\King Tubby - Dub.mp3 at the start",
                    &secrets
                ),
                "a click in [path] at the start"
            );
        }
        // Letters of every language survive.
        {
            assert_eq!(
                printable("El clic se oyó en el bajo \u{202e}\u{1b}ñ"),
                "El clic se oyó en el bajo ñ"
            );
        }
    }
}

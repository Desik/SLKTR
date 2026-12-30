//! What is connected, which tests fit, and whether this is a bad moment to test.

use crate::catalog::TESTS;
use crate::live::{App, AppError};
use crate::model::{Audience, Gear, Need, TestDef};
use slktr_core::midi::mapping::{LearnTarget, MidiAction};
use slktr_core::params::{ParamId, ParamKind};
use slktr_ipc::protocol::{
    AudioDevicesResult, AudioStatusResult, DeckSource, MidiStatusResult, MidiTargetsResult,
};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Shown at the start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub gear: Gear,
}

/// Something SLKTR cannot detect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Question {
    pub need: Need,
    pub text: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TestReadiness {
    pub id: &'static str,
    pub ready: bool,
    /// Plain words after "needs", e.g. `a controller with volume faders`.
    pub missing: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Readiness {
    pub found: Found,
    /// Not answered yet, and needed by a test that would otherwise be ready.
    pub questions: Vec<Question>,
    /// Every test this computer can show, in catalog order.
    pub tests: Vec<TestReadiness>,
}

/// Needs the suite asks the DJ about. The others are detected by SLKTR.
fn is_asked(need: Need) -> bool {
    matches!(
        need,
        Need::Turntable
            | Need::LineTurntable
            | Need::TimecodeRecord
            | Need::SplitterCable
            | Need::OldMapping
    )
}

fn missing_text(need: Need) -> &'static str {
    match need {
        Need::AsioOutput => "an ASIO sound interface",
        Need::ChosenOutput => "a chosen sound output",
        Need::DefaultOutput => "the system default sound output",
        Need::Headphones => "a headphone cue output",
        Need::Controller => "a MIDI controller",
        Need::VolumeFaders => "a controller with volume faders",
        Need::BandKnob => "a controller with band knobs",
        Need::LoadButton => "a controller with a load button",
        Need::TwoControls => "two mapped controls for one setting",
        Need::Turntable => "a turntable connected to a deck input",
        Need::LineTurntable => "a turntable on a line input",
        Need::TimecodeRecord => "a timecode record",
        Need::SplitterCable => "a splitter cable for the headphones",
        Need::OldMapping => "a MIDI mapping from SLKTR 0.2.1 or older",
    }
}

fn question_text(need: Need) -> &'static str {
    match need {
        Need::Turntable => "Is a turntable connected to a deck input?",
        Need::LineTurntable => "Is a turntable connected to a line input (not a phono input)?",
        Need::TimecodeRecord => "Do you have a timecode record?",
        Need::SplitterCable => "Do you have a splitter cable for the headphones?",
        Need::OldMapping => "Do you have a MIDI mapping that you saved in SLKTR 0.2.1 or older?",
        _ => "",
    }
}

fn need_key(need: Need) -> &'static str {
    match need {
        Need::AsioOutput => "asio_output",
        Need::ChosenOutput => "chosen_output",
        Need::DefaultOutput => "default_output",
        Need::Headphones => "headphones",
        Need::Controller => "controller",
        Need::VolumeFaders => "volume_faders",
        Need::BandKnob => "band_knob",
        Need::LoadButton => "load_button",
        Need::TwoControls => "two_controls",
        Need::Turntable => "turntable",
        Need::LineTurntable => "line_turntable",
        Need::TimecodeRecord => "timecode_record",
        Need::SplitterCable => "splitter_cable",
        Need::OldMapping => "old_mapping",
    }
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

fn system_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    }
}

fn default_host_name() -> &'static str {
    match std::env::consts::OS {
        "macos" => "CoreAudio",
        "linux" => "ALSA",
        _ => "System Default",
    }
}

/// User names that are too generic to remove from a device name without guessing.
const GENERIC_ACCOUNT_NAMES: &[&str] = &[
    "user",
    "users",
    "admin",
    "administrator",
    "home",
    "guest",
    "default",
    "owner",
    "audio",
    "music",
    "studio",
    "desktop",
    "laptop",
    "windows",
];

fn environment_user_names() -> Vec<String> {
    let mut names = Vec::new();
    for variable in ["USERNAME", "USER", "LOGNAME"] {
        let Ok(value) = std::env::var(variable) else {
            continue;
        };
        let name = value.trim();
        if name.chars().count() < 3 || !name.chars().any(|c| c.is_alphabetic()) {
            continue;
        }
        if GENERIC_ACCOUNT_NAMES
            .iter()
            .any(|generic| generic.eq_ignore_ascii_case(name))
        {
            continue;
        }
        if names
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(name))
        {
            continue;
        }
        names.push(name.to_owned());
    }
    names.sort_by_key(|name| std::cmp::Reverse(name.chars().count()));
    names
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Removes whole-word occurrences of `word` from `text`.
fn remove_whole_word(text: &str, word: &str) -> String {
    if word.is_empty() {
        return text.to_owned();
    }
    let haystack: Vec<char> = text.chars().collect();
    let needle: Vec<char> = word.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < haystack.len() {
        let fits = index + needle.len() <= haystack.len();
        let matches = fits
            && (0..needle.len()).all(|offset| {
                let a = haystack[index + offset];
                let b = needle[offset];
                if a.is_ascii() && b.is_ascii() {
                    a.eq_ignore_ascii_case(&b)
                } else {
                    a == b
                }
            });
        if matches {
            let before_ok = index == 0 || !is_word_char(haystack[index - 1]);
            let after_ok = index + needle.len() == haystack.len()
                || !is_word_char(haystack[index + needle.len()]);
            if before_ok && after_ok {
                index += needle.len();
                continue;
            }
        }
        out.push(haystack[index]);
        index += 1;
    }
    out
}

fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            if !last_space && !out.is_empty() {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    out.trim().to_owned()
}

/// Leaves a device name alone unless an account name appears as a clear whole word. Device
/// IDs and network addresses never enter Gear at all.
fn sanitize_device_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut text = trimmed.to_owned();
    for user in environment_user_names() {
        text = remove_whole_word(&text, &user);
    }
    let mut cleaned = collapse_spaces(&text);
    cleaned = collapse_spaces(&cleaned.replace("()", " ").replace("( )", " "));
    let cleaned = cleaned
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | ',' | ':'))
        .to_owned();
    if cleaned.is_empty() || !cleaned.chars().any(|c| c.is_alphanumeric()) {
        "Audio device".to_owned()
    } else {
        cleaned
    }
}

fn find_output_device<'a>(
    audio: &AudioStatusResult,
    devices: &'a AudioDevicesResult,
) -> Option<&'a slktr_ipc::protocol::AudioDevice> {
    if let Some(id) = audio.output_id.as_deref()
        && let Some(device) = devices.devices.iter().find(|device| device.id == id)
    {
        return Some(device);
    }
    let name = audio.output.as_deref()?.trim();
    if name.is_empty() {
        return None;
    }
    devices
        .devices
        .iter()
        .find(|device| device.name.trim().eq_ignore_ascii_case(name))
}

fn output_kind(audio: &AudioStatusResult, devices: &AudioDevicesResult) -> String {
    // The status names the device behind System Default, so the name alone cannot tell.
    if audio.system_default == Some(true) {
        return "System Default".to_owned();
    }
    let Some(name) = audio
        .output
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    else {
        return "System Default".to_owned();
    };
    if name.eq_ignore_ascii_case("default") || name.eq_ignore_ascii_case("system default") {
        return "System Default".to_owned();
    }
    match find_output_device(audio, devices) {
        Some(device) => {
            let host = device.host.trim();
            if host.to_ascii_lowercase().contains("asio") {
                "ASIO".to_owned()
            } else if cfg!(windows) || host.to_ascii_lowercase().contains("wasapi") {
                "Windows".to_owned()
            } else if host.is_empty() {
                default_host_name().to_owned()
            } else {
                host.to_owned()
            }
        }
        None => {
            if cfg!(windows) {
                "Windows".to_owned()
            } else {
                "System Default".to_owned()
            }
        }
    }
}

fn cue_route(audio: &AudioStatusResult) -> Option<&slktr_ipc::protocol::OutputRoute> {
    audio.routes.iter().find(|route| {
        route.bus == "cue"
            && route.active
            && !route.pair.trim().is_empty()
            && !route.pair.eq_ignore_ascii_case("off")
    })
}

fn headphones_text(audio: &AudioStatusResult) -> Option<String> {
    let route = cue_route(audio)?;
    let pair = route.pair.trim();
    let device = route
        .device
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .or_else(|| {
            audio
                .output
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
        })
        .map(sanitize_device_name)
        .filter(|name| !name.is_empty());
    Some(match device {
        Some(device) => format!("{device}, channels {pair}"),
        None => format!("channels {pair}"),
    })
}

fn deck_input_names(audio: &AudioStatusResult) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for route in &audio.inputs {
        if !matches!(route.slot.as_str(), "deck_a" | "deck_b") {
            continue;
        }
        if route.pair.trim().is_empty() || route.pair.eq_ignore_ascii_case("off") {
            continue;
        }
        let Some(device) = route
            .device
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let cleaned = sanitize_device_name(device);
        if !cleaned.is_empty()
            && !names
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&cleaned))
        {
            names.push(cleaned);
        }
    }
    names
}

fn build_gear(
    status: &slktr_ipc::protocol::AppStatusResult,
    audio: Option<&AudioStatusResult>,
    devices: &AudioDevicesResult,
    midi: &MidiStatusResult,
    told: &BTreeMap<Need, bool>,
) -> Gear {
    let output = audio
        .and_then(|audio| audio.output.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(sanitize_device_name)
        .filter(|name| !name.is_empty());
    let sample_rate = audio.and_then(|audio| {
        if audio.device_sample_rate > 0 {
            Some(audio.device_sample_rate)
        } else if audio.engine_sample_rate > 0 {
            Some(audio.engine_sample_rate)
        } else {
            None
        }
    });
    let controller = connected_controller(midi)
        .map(sanitize_device_name)
        .filter(|name| !name.is_empty());
    let mut told_answers = BTreeMap::new();
    for (need, answer) in told {
        if is_asked(*need) {
            told_answers.insert(
                need_key(*need).to_owned(),
                if *answer { "yes" } else { "no" }.to_owned(),
            );
        }
    }
    Gear {
        slktr_version: status.version.clone(),
        slktr_built: status
            .built
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        system: system_name().to_owned(),
        output,
        output_kind: audio.map(|audio| output_kind(audio, devices)),
        sample_rate,
        buffer_frames: audio.and_then(|audio| audio.buffer_frames),
        headphones: audio.and_then(headphones_text),
        controller,
        deck_inputs: audio.map(deck_input_names).unwrap_or_default(),
        told: told_answers,
    }
}

fn target_param(target: &str) -> Option<ParamId> {
    match LearnTarget::parse_canonical(target).ok()? {
        LearnTarget::Param(id) => Some(id),
        LearnTarget::Action(_) => None,
    }
}

fn target_action(target: &str) -> Option<MidiAction> {
    match LearnTarget::parse_canonical(target).ok()? {
        LearnTarget::Action(action) => Some(action),
        LearnTarget::Param(_) => None,
    }
}

/// The connected MIDI input, unless it is a loopback port. Windows has those by default, and SLKTR
/// connects to one when nothing else is there.
fn connected_controller(midi: &MidiStatusResult) -> Option<&str> {
    midi.input_port
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.to_lowercase().contains("loopback"))
}

fn detect_facts(
    audio: Option<&AudioStatusResult>,
    devices: &AudioDevicesResult,
    midi: &MidiStatusResult,
    targets: &MidiTargetsResult,
) -> HashSet<Need> {
    let mut facts = HashSet::new();
    if connected_controller(midi).is_some() {
        facts.insert(Need::Controller);
    }
    let volume_fader = |target: &str| {
        matches!(
            target_param(target),
            Some(id) if id == ParamId::DECK_A_FADER || id == ParamId::DECK_B_FADER
        )
    };
    if targets
        .targets
        .iter()
        .any(|target| !target.relative && volume_fader(&target.target))
    {
        facts.insert(Need::VolumeFaders);
    }
    if targets
        .targets
        .iter()
        .any(|target| target_param(&target.target).is_some_and(|id| id.band_gain_slot().is_some()))
    {
        facts.insert(Need::BandKnob);
    }
    if targets.targets.iter().any(|target| {
        matches!(
            target_action(&target.target),
            Some(MidiAction::CrateLoadSelected)
        )
    }) {
        facts.insert(Need::LoadButton);
    }
    // One absolute continuous parameter with two different sources.
    let mut sources: HashMap<ParamId, HashSet<&str>> = HashMap::new();
    for target in &targets.targets {
        if target.relative {
            continue;
        }
        let Some(id) = target_param(&target.target) else {
            continue;
        };
        if id.spec().kind != ParamKind::Continuous {
            continue;
        }
        sources
            .entry(id)
            .or_default()
            .insert(target.source.as_str());
    }
    if sources.values().any(|set| set.len() >= 2) {
        facts.insert(Need::TwoControls);
    }
    if let Some(audio) = audio {
        match output_kind(audio, devices).as_str() {
            "ASIO" => {
                facts.insert(Need::AsioOutput);
            }
            "System Default" => {
                facts.insert(Need::DefaultOutput);
            }
            _ => {
                facts.insert(Need::ChosenOutput);
            }
        }
        if cue_route(audio).is_some() {
            facts.insert(Need::Headphones);
        }
    }
    facts
}

fn told_answer(told: &[(Need, bool)], need: Need) -> Option<bool> {
    told.iter()
        .find(|(key, _)| *key == need)
        .map(|(_, answer)| *answer)
}

fn needs_turntable(need: Need) -> bool {
    matches!(need, Need::LineTurntable | Need::TimecodeRecord)
}

/// The answers, plus what follows from them: no turntable means no line turntable and no timecode
/// record, and either of those means there is a turntable.
fn with_implied(told: &BTreeMap<Need, bool>) -> Vec<(Need, bool)> {
    let mut answers = told.clone();
    if told
        .iter()
        .any(|(&need, &yes)| yes && needs_turntable(need))
    {
        answers.insert(Need::Turntable, true);
    }
    if answers.get(&Need::Turntable) == Some(&false) {
        answers.insert(Need::LineTurntable, false);
        answers.insert(Need::TimecodeRecord, false);
    }
    answers.into_iter().collect()
}

fn plain_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        many => {
            let (last, rest) = many.split_last().unwrap();
            format!("{} and {last}", rest.join(", "))
        }
    }
}

struct Assessment {
    ready: bool,
    missing: Option<String>,
    /// Questions whose answer could still make this test ready.
    prompts: Vec<Need>,
}

fn assess(needs: &[Need], facts: &HashSet<Need>, told: &[(Need, bool)]) -> Assessment {
    let mut missing: Vec<Need> = Vec::new();
    let mut unanswered: Vec<Need> = Vec::new();
    for &need in needs {
        if is_asked(need) {
            match told_answer(told, need) {
                Some(true) => {}
                Some(false) => missing.push(need),
                None => unanswered.push(need),
            }
        } else if !facts.contains(&need) {
            missing.push(need);
        }
    }
    let mut all_missing: Vec<Need> = missing.clone();
    all_missing.extend(unanswered.iter().copied());
    let ready = all_missing.is_empty();
    let missing_text = if all_missing.is_empty() {
        None
    } else {
        let texts: Vec<String> = all_missing
            .iter()
            .map(|need| missing_text(*need).to_owned())
            .collect();
        Some(plain_list(&texts))
    };
    // Ask only when every other need is met: then an answer can make the test ready.
    let prompts = if missing.is_empty() {
        unanswered
    } else {
        Vec::new()
    };
    Assessment {
        ready,
        missing: missing_text,
        prompts,
    }
}

/// The answers in an earlier [`Gear`], so nobody has to answer the same questions every time. A
/// turntable's own name in place of `yes` counts as yes.
pub fn told_before(gear: &Gear) -> BTreeMap<Need, bool> {
    [
        Need::SplitterCable,
        Need::OldMapping,
        Need::Turntable,
        Need::LineTurntable,
        Need::TimecodeRecord,
    ]
    .into_iter()
    .filter_map(|need| Some((need, gear.told.get(need_key(need))? != "no")))
    .collect()
}

/// `told` holds the answers so far. A need without an answer is treated as missing.
pub fn readiness(app: &mut dyn App, told: &BTreeMap<Need, bool>) -> Result<Readiness, AppError> {
    let status = app.status()?;
    let devices = app.audio_devices()?;
    let midi = app.midi_status()?;
    let targets = app.midi_targets()?;
    let audio = status.audio.clone();
    let gear = build_gear(&status, audio.as_ref(), &devices, &midi, told);
    let facts = detect_facts(audio.as_ref(), &devices, &midi, &targets);
    let answers = with_implied(told);

    let mut tests = Vec::new();
    let mut questions: Vec<Question> = Vec::new();
    for def in visible_tests() {
        let assessment = assess(def.needs, &facts, &answers);
        tests.push(TestReadiness {
            id: def.id,
            ready: assessment.ready,
            missing: assessment.missing,
        });
        for need in assessment.prompts {
            // Nobody without a turntable needs questions about its cable or its record.
            let need = if needs_turntable(need) && told_answer(&answers, Need::Turntable).is_none()
            {
                Need::Turntable
            } else {
                need
            };
            if questions.iter().any(|question| question.need == need) {
                continue;
            }
            let text = question_text(need);
            if !text.is_empty() {
                questions.push(Question { need, text });
            }
        }
    }
    Ok(Readiness {
        found: Found { gear },
        questions,
        tests,
    })
}

fn visible_tests() -> impl Iterator<Item = &'static TestDef> {
    TESTS.iter().filter(|test| audience_visible(test.audience))
}

/// Reasons not to test now, e.g. `Deck A is playing`. Empty when it is safe.
pub fn busy(app: &mut dyn App) -> Result<Vec<String>, AppError> {
    let status = app.status()?;
    let mut reasons = Vec::new();
    if status.recording == Some(true) {
        reasons.push("A recording is running".to_owned());
    }
    for (label, deck) in [("Deck A", &status.deck_a), ("Deck B", &status.deck_b)] {
        if deck.is_playing {
            reasons.push(format!("{label} is playing"));
        }
    }
    for (label, deck) in [("Deck A", &status.deck_a), ("Deck B", &status.deck_b)] {
        if deck.source == DeckSource::Live {
            reasons.push(format!("{label} is on LIVE"));
        }
    }
    if status.auto_dj == Some(true) {
        reasons.push("AutoDJ is on".to_owned());
    }
    Ok(reasons)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_core::midi::mapping::{BindingMode, MappingTable};
    use slktr_core::midi::presets::find_builtin_preset;
    use slktr_ipc::protocol::{
        AppMode, AppStatusResult, AudioDevice, AudioDevicesResult, AudioSetParams, ConsoleKind,
        DeckId, DeckStatusResult, DvsDeckSummary, DvsLockState, DvsMode, DvsStatusResult,
        DvsTelemetryResult, InputRoute, IsolatorMode, LayoutKind, MidiMonitorResult,
        MidiStatusResult, MidiTarget, MidiTargetsResult, OutputRoute,
    };

    struct FakeApp {
        status: AppStatusResult,
        devices: AudioDevicesResult,
        midi: MidiStatusResult,
        targets: MidiTargetsResult,
    }

    impl App for FakeApp {
        fn now_ms(&mut self) -> u64 {
            1_798_502_340_000
        }

        fn status(&mut self) -> Result<AppStatusResult, AppError> {
            Ok(self.status.clone())
        }

        fn isolator_mode(&mut self) -> Result<IsolatorMode, AppError> {
            Ok(IsolatorMode::SoundSystem)
        }

        fn audio_devices(&mut self) -> Result<AudioDevicesResult, AppError> {
            Ok(self.devices.clone())
        }

        fn dvs_status(&mut self) -> Result<DvsStatusResult, AppError> {
            Err(AppError::Other("not needed".into()))
        }

        fn dvs_telemetry(&mut self, _deck: DeckId) -> Result<DvsTelemetryResult, AppError> {
            Err(AppError::Other("not needed".into()))
        }

        fn midi_status(&mut self) -> Result<MidiStatusResult, AppError> {
            Ok(self.midi.clone())
        }

        fn midi_targets(&mut self) -> Result<MidiTargetsResult, AppError> {
            Ok(self.targets.clone())
        }

        fn midi_monitor(&mut self, _after: Option<u64>) -> Result<MidiMonitorResult, AppError> {
            Err(AppError::Other("not needed".into()))
        }

        fn set_isolator_mode(&mut self, _mode: IsolatorMode) -> Result<(), AppError> {
            Ok(())
        }

        fn set_pickup(&mut self, _on: bool) -> Result<(), AppError> {
            Ok(())
        }

        fn set_audio(&mut self, _params: &AudioSetParams) -> Result<(), AppError> {
            Ok(())
        }

        fn reload_library(&mut self) -> Result<(), AppError> {
            Ok(())
        }
    }

    fn deck(id: DeckId) -> DeckStatusResult {
        DeckStatusResult {
            deck: id,
            source: DeckSource::File,
            loading: false,
            is_playing: false,
            playhead_samples: 0,
            playhead_seconds: 0.0,
            sample_rate: 48_000,
            duration_seconds: 0.0,
            playback_rate: 1.0,
            bpm: None,
            key: None,
            title: None,
            artist: None,
            path_key: None,
            loop_active: false,
            loop_beats: None,
            sync: false,
            master: false,
            quantize: false,
            load_error: None,
            dvs: None,
            mixer: None,
        }
    }

    fn status_with(audio: Option<AudioStatusResult>) -> AppStatusResult {
        AppStatusResult {
            version: "0.2.2".into(),
            pid: 1,
            mode: AppMode {
                console: ConsoleKind::Dj,
                layout: LayoutKind::DualDeck,
            },
            tooltip_mode: Default::default(),
            locale: Default::default(),
            audio_running: true,
            master_deck: None,
            crossfader: 0.0,
            deck_a: deck(DeckId::A),
            deck_b: deck(DeckId::B),
            mic: None,
            fx: None,
            audio,
            update: None,
            built: Some("2026-12-28 19:12".into()),
            recording: None,
            auto_dj: None,
            enter_deck: None,
            cue_split: None,
        }
    }

    fn device(id: &str, name: &str, host: &str) -> AudioDevice {
        AudioDevice {
            id: id.into(),
            name: name.into(),
            host: host.into(),
            input_channels: 2,
            output_channels: 2,
            default_input: false,
            default_output: false,
            sample_rates: vec![48_000],
            buffer_frames_min: Some(64),
            buffer_frames_max: Some(1024),
        }
    }

    fn audio_status(
        output: Option<&str>,
        output_id: Option<&str>,
        with_cue: bool,
    ) -> AudioStatusResult {
        let mut routes = vec![OutputRoute {
            bus: "master".into(),
            device: output.map(str::to_owned),
            device_id: output_id.map(str::to_owned),
            pair: "1/2".into(),
            active: true,
        }];
        routes.push(if with_cue {
            OutputRoute {
                bus: "cue".into(),
                device: output.map(str::to_owned),
                device_id: output_id.map(str::to_owned),
                pair: "3/4".into(),
                active: true,
            }
        } else {
            OutputRoute {
                bus: "cue".into(),
                device: None,
                device_id: None,
                pair: "off".into(),
                active: false,
            }
        });
        AudioStatusResult {
            running: true,
            output: output.map(str::to_owned),
            output_id: output_id.map(str::to_owned),
            system_default: Some(false),
            engine_sample_rate: 48_000,
            device_sample_rate: 48_000,
            buffer_frames: Some(256),
            output_latency_ms: Some(5.3),
            full_duplex: false,
            booth_gain_db: 0.0,
            routes,
            inputs: vec![InputRoute {
                slot: "deck_a".into(),
                device: Some("Turntable In".into()),
                device_id: Some("in-42".into()),
                pair: "1/2".into(),
                mode: "live".into(),
                sample_rate: Some(48_000),
                active: true,
            }],
            hotplug: slktr_ipc::protocol::HotplugState::Ready,
            device_generation: 1,
            xruns: 0,
            last_error: None,
        }
    }

    fn midi_status(input: Option<&str>, soft_takeover: bool) -> MidiStatusResult {
        MidiStatusResult {
            input_port: input.map(str::to_owned),
            wanted_input_port: None,
            input_status: String::new(),
            output_port: None,
            wanted_output_port: None,
            output_status: String::new(),
            feedback_enabled: false,
            soft_takeover,
            active_preset: String::new(),
            binding_count: 0,
            led_rule_count: 0,
            dropped_in: 0,
            dropped_out: 0,
            learn_active: false,
        }
    }

    fn targets_from_preset(name: &str) -> MidiTargetsResult {
        let profile = find_builtin_preset(name).unwrap();
        let table = MappingTable::from_profile(&profile).unwrap();
        let targets = table
            .bindings()
            .iter()
            .enumerate()
            .map(|(index, binding)| MidiTarget {
                source: format!("ch{:?}:binding{index}", binding.channel),
                target: binding.target().canonical_key(),
                relative: binding.mode == BindingMode::Relative || binding.encoding.is_some(),
            })
            .collect();
        MidiTargetsResult { targets }
    }

    fn app_for(targets: MidiTargetsResult) -> FakeApp {
        FakeApp {
            status: status_with(Some(audio_status(
                Some("Studio Interface"),
                Some("asio-1"),
                true,
            ))),
            devices: AudioDevicesResult {
                generation: 1,
                devices: vec![
                    device("asio-1", "Studio Interface", "ASIOnew"),
                    device("wasapi-1", "Studio Interface", "WASAPI"),
                    device("wasapi-2", "Speakers", "WASAPI"),
                ],
            },
            midi: midi_status(Some("RP-8000 MK2"), false),
            targets,
        }
    }

    #[test]
    fn controller_facts_come_from_the_port_and_its_mappings() {
        // A loopback port is not a controller.
        {
            let devices = AudioDevicesResult {
                generation: 1,
                devices: Vec::new(),
            };
            let targets = targets_from_preset("Generic 2-Deck Controller");
            let midi = midi_status(Some("Default App Loopback (A)"), false);
            let facts = detect_facts(None, &devices, &midi, &targets);
            assert!(!facts.contains(&Need::Controller), "{facts:?}");
        }
        // Rp8000 preset has no volume faders or band knobs but has load button.
        {
            let rp = targets_from_preset("Reloop RP-8000 MK2");
            let devices = AudioDevicesResult {
                generation: 1,
                devices: Vec::new(),
            };
            let midi = midi_status(Some("RP-8000 MK2"), false);
            let facts = detect_facts(None, &devices, &midi, &rp);
            assert!(!facts.contains(&Need::VolumeFaders), "{facts:?}");
            assert!(!facts.contains(&Need::BandKnob), "{facts:?}");
            assert!(facts.contains(&Need::LoadButton), "{facts:?}");
            assert!(facts.contains(&Need::Controller), "{facts:?}");
            assert!(!facts.contains(&Need::TwoControls), "{facts:?}");

            let assessment = assess(&[Need::VolumeFaders], &facts, &[]);
            assert!(!assessment.ready);
            assert_eq!(
                assessment.missing.as_deref(),
                Some("a controller with volume faders")
            );
            let assessment = assess(&[Need::BandKnob], &facts, &[]);
            assert!(!assessment.ready);
            assert_eq!(
                assessment.missing.as_deref(),
                Some("a controller with band knobs")
            );

            let mut app = app_for(rp);
            let ready = readiness(&mut app, &BTreeMap::new()).unwrap();
            assert_eq!(ready.found.gear.controller.as_deref(), Some("RP-8000 MK2"));
            for test in &ready.tests {
                let Some(def) = crate::catalog::find(test.id) else {
                    continue;
                };
                if def.needs.contains(&Need::VolumeFaders) {
                    assert!(!test.ready, "{}", test.id);
                    assert!(
                        test.missing
                            .as_deref()
                            .is_some_and(|missing| missing.contains("volume faders")),
                        "{}: {:?}",
                        test.id,
                        test.missing
                    );
                }
                if def.needs.contains(&Need::BandKnob) {
                    assert!(!test.ready, "{}", test.id);
                    assert!(
                        test.missing
                            .as_deref()
                            .is_some_and(|missing| missing.contains("band knobs")),
                        "{}: {:?}",
                        test.id,
                        test.missing
                    );
                }
            }
        }
        // Generic two deck preset has volume faders and band knobs.
        {
            let generic = targets_from_preset("Generic 2-Deck Controller");
            let devices = AudioDevicesResult {
                generation: 1,
                devices: Vec::new(),
            };
            let midi = midi_status(Some("Generic Controller"), false);
            let facts = detect_facts(None, &devices, &midi, &generic);
            assert!(facts.contains(&Need::VolumeFaders), "{facts:?}");
            assert!(facts.contains(&Need::BandKnob), "{facts:?}");
            assert!(facts.contains(&Need::LoadButton), "{facts:?}");
            assert!(facts.contains(&Need::Controller), "{facts:?}");

            let assessment = assess(&[Need::VolumeFaders], &facts, &[]);
            assert!(assessment.ready, "{:?}", assessment.missing);
            assert_eq!(assessment.missing, None);
            let assessment = assess(&[Need::BandKnob], &facts, &[]);
            assert!(assessment.ready, "{:?}", assessment.missing);

            let mut app = app_for(generic);
            let ready = readiness(&mut app, &BTreeMap::new()).unwrap();
            for test in &ready.tests {
                let Some(def) = crate::catalog::find(test.id) else {
                    continue;
                };
                if def.needs.contains(&Need::VolumeFaders) {
                    assert!(
                        test.missing
                            .as_deref()
                            .is_none_or(|missing| !missing.contains("volume faders")),
                        "{}: {:?}",
                        test.id,
                        test.missing
                    );
                }
                if def.needs.contains(&Need::BandKnob) {
                    assert!(
                        test.missing
                            .as_deref()
                            .is_none_or(|missing| !missing.contains("band knobs")),
                        "{}: {:?}",
                        test.id,
                        test.missing
                    );
                }
            }
        }
        // Relative faders and two absolute sources are counted right.
        {
            let devices = AudioDevicesResult {
                generation: 1,
                devices: Vec::new(),
            };
            let midi = midi_status(Some("Controller"), false);
            let relative = MidiTargetsResult {
                targets: vec![MidiTarget {
                    source: "ch1:cc1".into(),
                    target: "param:deck_a_fader".into(),
                    relative: true,
                }],
            };
            let facts = detect_facts(None, &devices, &midi, &relative);
            assert!(!facts.contains(&Need::VolumeFaders));
            assert!(!facts.contains(&Need::BandKnob));

            let two = MidiTargetsResult {
                targets: vec![
                    MidiTarget {
                        source: "ch1:cc1".into(),
                        target: "param:deck_a_fader".into(),
                        relative: false,
                    },
                    MidiTarget {
                        source: "ch2:cc1".into(),
                        target: "param:deck_a_fader".into(),
                        relative: false,
                    },
                    MidiTarget {
                        source: "ch1:cc2".into(),
                        target: "param:sub_gain".into(),
                        relative: false,
                    },
                ],
            };
            let facts = detect_facts(None, &devices, &midi, &two);
            assert!(facts.contains(&Need::VolumeFaders));
            assert!(facts.contains(&Need::BandKnob));
            assert!(facts.contains(&Need::TwoControls));

            let one_absolute_one_relative = MidiTargetsResult {
                targets: vec![
                    MidiTarget {
                        source: "ch1:cc1".into(),
                        target: "param:deck_a_fader".into(),
                        relative: false,
                    },
                    MidiTarget {
                        source: "ch2:cc1".into(),
                        target: "param:deck_a_fader".into(),
                        relative: true,
                    },
                ],
            };
            let facts = detect_facts(None, &devices, &midi, &one_absolute_one_relative);
            assert!(!facts.contains(&Need::TwoControls));
        }
    }

    #[test]
    fn gear_is_named_without_ids_or_account_names() {
        // Gear has output kind names and no ids.
        {
            let preset = find_builtin_preset("Reloop RP-8000 MK2").unwrap();
            let table = MappingTable::from_profile(&preset).unwrap();
            let targets = MidiTargetsResult {
                targets: table
                    .bindings()
                    .iter()
                    .map(|binding| MidiTarget {
                        source: "ch1:cc1".into(),
                        target: binding.target().canonical_key(),
                        relative: false,
                    })
                    .collect(),
            };
            let mut app = app_for(targets);
            let ready = readiness(&mut app, &BTreeMap::new()).unwrap();
            let gear = &ready.found.gear;
            assert_eq!(gear.slktr_version, "0.2.2");
            assert_eq!(gear.slktr_built.as_deref(), Some("2026-12-28 19:12"));
            assert_eq!(gear.system, system_name());
            assert_eq!(gear.output.as_deref(), Some("Studio Interface"));
            assert_eq!(gear.output_kind.as_deref(), Some("ASIO"));
            assert_eq!(gear.sample_rate, Some(48_000));
            assert_eq!(gear.buffer_frames, Some(256));
            assert_eq!(
                gear.headphones.as_deref(),
                Some("Studio Interface, channels 3/4")
            );
            assert_eq!(gear.controller.as_deref(), Some("RP-8000 MK2"));
            assert_eq!(gear.deck_inputs, ["Turntable In"]);
            let all = format!("{gear:?}");
            assert!(!all.contains("asio-1"), "{all}");
            assert!(!all.contains("in-42"), "{all}");

            // Bypass the app's WASAPI output: it is a named Windows output.
            app.status = status_with(Some(audio_status(
                Some("Speakers"),
                Some("wasapi-2"),
                false,
            )));
            let ready = readiness(&mut app, &BTreeMap::new()).unwrap();
            assert_eq!(ready.found.gear.output_kind.as_deref(), Some("Windows"));
            assert!(ready.found.gear.headphones.is_none());

            // System Default has no device name.
            app.status = status_with(Some(audio_status(None, None, false)));
            let ready = readiness(&mut app, &BTreeMap::new()).unwrap();
            assert_eq!(
                ready.found.gear.output_kind.as_deref(),
                Some("System Default")
            );
            assert!(ready.found.gear.output.is_none());
        }
        // System default counts as such although its device has a name.
        {
            let mut app = app_for(targets_from_preset("Generic 2-Deck Controller"));
            app.status.audio.as_mut().unwrap().system_default = Some(true);
            let ready = readiness(&mut app, &BTreeMap::new()).unwrap();
            assert_eq!(
                ready.found.gear.output_kind.as_deref(),
                Some("System Default")
            );
            assert!(ready.found.gear.output.is_some());
            let is_ready = |id: &str| ready.tests.iter().any(|test| test.id == id && test.ready);
            assert_eq!(is_ready("A7"), cfg!(windows));
            assert!(!is_ready("A1") && !is_ready("A6"));
        }
        // Device names drop a clear account name and leave generic ones.
        {
            assert_eq!(
                sanitize_device_name("  Studio   Interface  "),
                "Studio Interface"
            );
            assert_eq!(sanitize_device_name(""), "");
            assert!(!sanitize_device_name("()").is_empty());
            let user = environment_user_names().into_iter().next();
            if let Some(user) = user {
                let name = format!("Studio {user} Interface");
                let cleaned = sanitize_device_name(&name);
                assert!(
                    !cleaned.to_lowercase().contains(&user.to_lowercase()),
                    "{cleaned}"
                );
                assert_eq!(cleaned, "Studio Interface");
                // Inside a longer word it is not removed.
                let joined = format!("Studio {user}X Interface");
                assert!(sanitize_device_name(&joined).contains(&format!("{user}X")));
            }
        }
    }

    #[test]
    fn questions_and_listed_tests_fit_the_dj() {
        // Asked needs make questions only when an answer can help.
        {
            let mut facts = HashSet::new();
            facts.insert(Need::Controller);
            let alone = assess(&[Need::Turntable], &facts, &[]);
            assert!(!alone.ready);
            assert_eq!(
                alone.missing.as_deref(),
                Some("a turntable connected to a deck input")
            );
            assert_eq!(alone.prompts, [Need::Turntable]);

            // Another missing need means the question cannot make the test ready yet.
            let blocked = assess(&[Need::Turntable, Need::VolumeFaders], &facts, &[]);
            assert!(!blocked.ready);
            assert!(blocked.prompts.is_empty());
            assert!(blocked.missing.as_deref().unwrap().contains("turntable"));

            let answered_yes = [(Need::Turntable, true)];
            let done = assess(&[Need::Turntable], &facts, &answered_yes);
            assert!(done.ready);
            assert!(done.prompts.is_empty());

            let answered_no = [(Need::Turntable, false)];
            let decided = assess(
                &[Need::Turntable, Need::TimecodeRecord],
                &facts,
                &answered_no,
            );
            assert!(!decided.ready);
            assert!(decided.prompts.is_empty());
            assert_eq!(
                decided.missing.as_deref(),
                Some("a turntable connected to a deck input and a timecode record")
            );
        }
        // A dj without a turntable gets one turntable question.
        {
            let mut app = app_for(targets_from_preset("Generic 2-Deck Controller"));
            let asked = |app: &mut FakeApp, told: &BTreeMap<Need, bool>| {
                let ready = readiness(app, told).unwrap();
                let needs: Vec<Need> = ready.questions.iter().map(|q| q.need).collect();
                needs
            };
            let first = asked(&mut app, &BTreeMap::new());
            assert!(first.contains(&Need::Turntable), "{first:?}");
            assert!(
                !first.iter().any(|&need| needs_turntable(need)),
                "{first:?}"
            );

            let no = BTreeMap::from([(Need::Turntable, false)]);
            assert!(
                !asked(&mut app, &no)
                    .iter()
                    .any(|&need| needs_turntable(need))
            );
            let ready = readiness(&mut app, &no).unwrap();
            for test in ready.tests.iter().filter(|test| test.id.starts_with('V')) {
                assert!(!test.ready, "{}", test.id);
            }

            let yes = BTreeMap::from([(Need::Turntable, true)]);
            assert!(asked(&mut app, &yes).contains(&Need::TimecodeRecord));
        }
        // Developer tests are never listed.
        {
            let mut app = app_for(targets_from_preset("Generic 2-Deck Controller"));
            let ready = readiness(&mut app, &BTreeMap::new()).unwrap();
            for test in &ready.tests {
                if let Some(def) = crate::catalog::find(test.id) {
                    assert_ne!(def.audience, Audience::Developer, "{}", test.id);
                    assert!(audience_visible(def.audience), "{}", test.id);
                }
            }
        }
    }

    #[test]
    fn busy_lists_plain_reasons_in_order() {
        let mut app = app_for(targets_from_preset("Generic 2-Deck Controller"));
        assert!(busy(&mut app).unwrap().is_empty());

        app.status.recording = Some(true);
        app.status.deck_a.is_playing = true;
        app.status.deck_b.source = DeckSource::Live;
        app.status.deck_b.dvs = Some(DvsDeckSummary {
            mode: DvsMode::Abs,
            effective_mode: DvsMode::Abs,
            lock: DvsLockState::Locked,
            riaa: false,
        });
        app.status.auto_dj = Some(true);
        assert_eq!(
            busy(&mut app).unwrap(),
            vec![
                "A recording is running",
                "Deck A is playing",
                "Deck B is on LIVE",
                "AutoDJ is on",
            ]
        );
    }
}

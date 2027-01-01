---
title: Command Line and AI Assistants
description: Control SLKTR decks, Mic Channel, FX Rack, audio routing, DVS (including Sticker Lock), MIDI, recording, tooltip and isolator settings, updates and equipment tests via slktr-cli, JSON-RPC IPC, and slktr-mcp.
order: 13
---

# Command Line and AI Assistants

SLKTR ships with **`slktr-cli`** for terminal scripts and **`slktr-mcp`** for AI assistants. Both talk to the running app over JSON-RPC 2.0 and access `library.db` directly for offline library work.

## Global `slktr-cli` options and exit codes

All `slktr-cli` commands accept these global options:

| Flag | Environment variable | Purpose |
| --- | --- | --- |
| `--json` | — | Print a single JSON document instead of human-readable text. |
| `--db <PATH>` | `SLKTR_DB_PATH` | Override the path to `library.db`. |
| `--endpoint <NAME_OR_PATH>` | `SLKTR_IPC_ENDPOINT` | Override the local IPC pipe/socket. |
| `--tcp <IP:PORT>` | `SLKTR_IPC_TCP` | Connect over TCP instead of the local socket. |
| `--token <SECRET>` | `SLKTR_IPC_TOKEN` | Shared secret for TCP auth (prefer the env var so arguments stay private). |
| `--no-reload` | — | Skip notifying the running app after library edits. |

| Exit code | Meaning |
| --- | --- |
| `0` | Success |
| `1` | File, library, analysis or connection error, or a setting value the app rejects |
| `2` | Invalid arguments or connection settings (including `mic set`, `fx set`, `audio set`, `dvs set`, `midi set` or `settings set` with nothing to change) |
| `3` | SLKTR is not running, or is still starting |
| `4` | SLKTR refused the command, timed out, was busy, or rejected the token |

## `slktr-cli` command overview

There are 17 top-level commands:

| Command | Needs SLKTR open? | What it does |
| --- | --- | --- |
| `ping` | Yes | Check that SLKTR is running and show its version and process ID. |
| `status` | Yes | Show the app, both decks, Mic, FX, audio, tooltip settings and cached update summaries. |
| `settings` | Yes | Read or change tooltip detail, the language of the app (`en` or `es`) and isolator mode. |
| `update` | Yes | Show the cached update result, or use `--check` for a fresh check. |
| `reload` | Yes | Make SLKTR re-read `library.db`. |
| `deck` | Yes | Show, load, play, pause, cue, beat jump or Instant Double a deck. |
| `mic` | Yes | Read or change Mic Channel settings. |
| `fx` | Yes | Read or change Sound System FX Rack settings. |
| `audio` | Yes | List audio devices and read or change routing, sample rate, buffer and booth level. |
| `dvs` | Yes | Read or change timecode vinyl settings, calibrate and read telemetry. |
| `midi` | Yes | Read or change MIDI ports and settings, show incoming messages, learn controls and manage presets. |
| `record` | Yes | Start, stop, mark and check a recording. |
| `test` | Guided tests: yes. List and report: no. | Check SLKTR with your own equipment, one step at a time. See [Test Your Equipment](equipment-tests.md). |
| `library` | Either way | Scan, analyze, search and tag the library. Check it, back it up, and import from or export to other DJ programs. |
| `usb` | Without the app | Copy crates and their music to a USB drive. |
| `crates` | Without the app | List static crates and their tracks. |
| `smart-crates` | Without the app | List Smart Crates and the tracks they match. |

## `slktr-cli` command reference

### App and decks (requires SLKTR open)

```powershell
slktr-cli ping
slktr-cli status                          # app, both decks, Mic, FX, audio, tooltip settings and cached update summaries
slktr-cli settings status                 # tooltip mode, language and isolator mode
slktr-cli settings set --tooltip-mode simple --locale es
slktr-cli update                          # show cached update status
slktr-cli update --check                  # check for a newer release now and wait for the result
slktr-cli reload                          # make SLKTR re-read library.db

slktr-cli deck status a
slktr-cli deck load a "D:\Music\tune.flac"  # loads paused; waits for decode
slktr-cli deck play a
slktr-cli deck pause a
slktr-cli deck toggle a
slktr-cli deck cue a
slktr-cli deck jump a -4                  # negative jumps back, non-zero integer
slktr-cli deck double a                   # copies Deck A onto Deck B (or pass target deck)
```

`deck load` waits for decoding to finish and returns an error if decoding fails, leaving the previous track intact. SLKTR refuses to load onto a playing deck or a **LIVE** deck.

`deck status` also shows the deck's mixer channel: **GAIN**, volume (silent at `-60 dB`, up to `0 dB`), sound bands, headphone cue and, on **LIVE**, the **RIAA**, **HPF**, **WIDTH** and **BUFFER** settings. If the isolator mode or **KILL** lowers a band, the stored value is shown too. `status` also shows recording, AutoDJ, the **ENTER** deck and headphone **SPLIT**. These are read-only here.

#### App settings

```powershell
slktr-cli settings status
slktr-cli settings set --tooltip-mode detailed --locale en
slktr-cli settings set --tooltip-mode simple --locale es
slktr-cli settings set --locale es        # change only the language
slktr-cli settings set --isolator-mode club
```

| Flag | Values |
| --- | --- |
| `--tooltip-mode <MODE>` | `detailed`, `simple`, `off` (case does not matter) |
| `--locale <LANG>` | `en` (English) or `es` (Spanish) |
| `--isolator-mode <MODE>` | `sound_system`, `club` or `standard`. It changes the sound of both decks at once |

`settings set` needs at least one flag. It updates the running app at once, saves the choice to `settings.json`, and prints the resulting `tooltip_mode`, `locale` and `isolator_mode`. `--locale` changes the language of the whole app. Equipment labels such as CUE and SYNC stay the same, and so do shortcuts. The command line, the MCP tools and the logs always use English.

#### Updates

```powershell
slktr-cli update                          # last known result, plus whether the daily check is on
slktr-cli update --check                  # ask for a fresh check and wait for the result
```

`update --check` waits up to about 6 seconds for the background check to finish; each network request gives up after 4 seconds. SLKTR checks the website's static `https://slktr.app/latest.json` first and automatically falls back to `https://api.github.com/repos/desik/slktr/releases/latest` if that file cannot be fetched or read. Set `SLKTR_UPDATE_URL` to an `https://` address before starting SLKTR to use another source; this turns off the GitHub fallback. Results are cached for 24 hours in `update_check.json` beside `settings.json`. A failed check is silent and keeps the last known result. Neither the app nor the CLI downloads or installs an update.

### Mic Channel (requires SLKTR open)

```powershell
slktr-cli mic status
slktr-cli mic set --enabled true --gain 0 --hpf 90 --eq-low -2 --eq-high 3
slktr-cli mic set --talkover true --talkover-depth -12 --talkover-threshold -28
slktr-cli mic set --echo-send 0.35 --reverb-send 0.25 --mute false
slktr-cli mic set --pitch-st -3 --voice-filter 0
slktr-cli mic set --device default        # or exact device name
```

| Flag | Range / Values |
| --- | --- |
| `--enabled <BOOL>` | `true` / `false` |
| `--device <NAME>` | Device name, or `default` / `""` for system default |
| `--gain <DB>` | `-60` to `12` |
| `--hpf <HZ>` | `0` (off), or `20` to `300` (values `0 < hz < 20` are rejected) |
| `--eq-low <DB>`, `--eq-high <DB>` | `-12` to `12` |
| `--mute <BOOL>` | `true` / `false` |
| `--talkover <BOOL>` | `true` / `false` |
| `--talkover-depth <DB>` | `-24` to `0` |
| `--talkover-threshold <DB>` | `-48` to `-6` |
| `--echo-send <GAIN>`, `--reverb-send <GAIN>` | `0` to `1` |
| `--pitch-st <ST>` | `-12` to `12` semitones; `0` leaves the voice unchanged |
| `--voice-filter <GAIN>` | `0` (off) to `1` (full megaphone) |

`mic status` shows both values. A value out of range changes nothing.

### Sound System FX Rack (requires SLKTR open)

```powershell
slktr-cli fx status
slktr-cli fx set --echo-enabled true --echo-sync true --echo-division 1/8d --echo-feedback 0.65
slktr-cli fx set --echo-saturation 0.4 --echo-ping-pong true --echo-to-reverb 0.35
slktr-cli fx set --echo-time-mode clean
slktr-cli fx set --reverb-enabled true --reverb-kind spring --reverb-decay 0.7 --reverb-pre-delay 18
slktr-cli fx set --return-hpf 90 --return-level 0.9 --return-kill false
slktr-cli fx set --deck-a-echo 0.5 --deck-a-reverb 0.25 --siren-echo 0.6
```

| Group | Flags and valid ranges |
| --- | --- |
| **Tape Echo** | `--echo-enabled <BOOL>`, `--echo-time <MS>` (`20..2000`), `--echo-sync <BOOL>`, `--echo-division <1/4\|1/8d\|1/8>`, `--echo-feedback <GAIN>` (`0..1.05`), `--echo-tone <GAIN>` (`0..1`), `--echo-filter <HZ>` (`20..20000`), `--echo-saturation <GAIN>` (`0..1`), `--echo-ping-pong <BOOL>`, `--echo-to-reverb <GAIN>` (`0..1`), `--echo-return <GAIN>` (`0..1.5`), `--echo-time-mode <tape\|clean>` |
| **Reverb** | `--reverb-enabled <BOOL>`, `--reverb-kind <spring\|room>`, `--reverb-decay <GAIN>` (`0..1`), `--reverb-damping <GAIN>` (`0..1`), `--reverb-tone <GAIN>` (`0..1`), `--reverb-pre-delay <MS>` (`0..120`), `--reverb-return <GAIN>` (`0..1.5`) |
| **Master Return** | `--return-level <GAIN>` (`0..1`), `--return-hpf <HZ>` (`20..600`), `--return-kill <BOOL>` |
| **Per-Source Sends** | `--deck-a-echo`, `--deck-a-reverb`, `--deck-b-echo`, `--deck-b-reverb`, `--mic-echo`, `--mic-reverb`, `--siren-echo`, `--siren-reverb` (all `0..1`) |

### Audio devices and routing (requires SLKTR open)

```powershell
slktr-cli audio devices                   # names, IDs, channels, rates and buffer sizes
slktr-cli audio devices --refresh         # scan the hardware again
slktr-cli audio status
slktr-cli audio set --output "My Interface" --master 1/2 --cue 3/4 --booth 5/6
slktr-cli audio set --rate 44100
slktr-cli audio set --buffer 256 --booth-gain-db -6
slktr-cli audio set --deck-a-in-device "My Interface" --deck-a-in 1/2
slktr-cli audio set --cue off
```

`audio set` needs at least one setting besides `--force`. A device is an ID or a name from `audio devices`. Use the ID if two devices share a name. A pair is `1/2`, `3/4`, `5/6` and so on. The device list comes from a background scan, so `audio devices` returns without waiting for the hardware; `--refresh` asks for a new scan and you can call `audio devices` again to get the updated list. Applying a routing change fades active outputs out over 8 ms and new streams in over 8 ms to prevent clicks. Changing the sample rate restarts the audio for a moment and is refused while a recording is running. If the device does not support the chosen rate, SLKTR runs at the other rate and keeps the choice. If SLKTR skipped an ASIO driver that closed it at launch, any `audio set` except `--booth-gain-db` alone lets the driver load again.

| Flag | Values |
| --- | --- |
| `--output <DEV>` | Main output device, or `default` for the system default |
| `--rate <HZ>` | `44100` or `48000`; the default is `48000` |
| `--buffer <FRAMES>` | Buffer size in frames |
| `--master <PAIR>` | Output pair for the main mix |
| `--cue <PAIR>`, `--booth <PAIR>` | Output pair, or `off` |
| `--cue-device <DEV>`, `--booth-device <DEV>` | Device, or `default` to share the main output |
| `--booth-gain-db <DB>` | `-60` (silent) to `6` |
| `--deck-a-in-device <DEV>`, `--deck-b-in-device <DEV>`, `--mic-in-device <DEV>` | Input device, or `default` |
| `--deck-a-in <PAIR>`, `--deck-b-in <PAIR>`, `--mic-in <PAIR>` | Input pair |
| `--force` | Apply the change even if it interrupts a playing deck |

While a deck is playing, SLKTR refuses routing changes that would interrupt it, and exits with code `4`. Stop the deck first, or add `--force`. A deck also counts as playing when it is on **LIVE**, in `THRU`, or moved by timecode. A change to `--booth-gain-db` alone always applies.

### DVS timecode (requires SLKTR open)

DVS is off by default (`dvs_enabled: false`). Turn it on in **Settings**, then **DVS**, or with `--dvs-enabled true` before switching a deck out of `int` or starting calibration.

```powershell
slktr-cli dvs status
slktr-cli dvs set a --dvs-enabled true    # enable DVS across the app (false returns both decks to int)
slktr-cli dvs mode a rel                  # int, abs, rel or thru
slktr-cli dvs set a --format serato_vinyl_a --riaa true --input-gain-db 12
slktr-cli dvs set a --on-signal-loss hold --hold-ms 500 --auto-relock true
slktr-cli dvs set a --lead-in-offset 12.5   # Sticker Lock anchor for ABS, in seconds
slktr-cli dvs calibrate a                 # start, cancel or reset; start is the default
slktr-cli dvs telemetry a --watch         # about ten lines a second; Ctrl+C stops it
slktr-cli --json dvs telemetry a --scope 256
```

`dvs status` includes the lead-in and Sticker Lock offsets (`lead_in_seconds` and `lead_in_offset_secs`). `dvs telemetry` reports both `raw_timecode_seconds` (the raw absolute record position) and `timecode_seconds` (the position after the lead-in and Sticker Lock offsets). The live DVS platter indicator on the deck turns with the record only in the app window, when DVS is on and the deck is in `ABS` or `REL`.

`dvs calibrate` returns at once. Play the record at normal speed and follow the progress with `dvs status`. See [Timecode Vinyl](timecode-vinyl.md) for setup, Sticker Lock and the [known limits](timecode-vinyl.md#known-limits).

| `dvs set <a\|b>` flag | Values |
| --- | --- |
| `--dvs-enabled <BOOL>` | `true` / `false`; turns DVS on or off across the app (turning off returns both decks to `int`) |
| `--mode <MODE>` | `int`, `abs`, `rel`, `thru` |
| `--format <FORMAT>` | `serato_vinyl_a`, `serato_vinyl_b`, `serato_cd`, `traktor_vinyl_a`, `traktor_vinyl_b`, `traktor_mk2`, `mixvibes_vinyl` |
| `--riaa <BOOL>` | `true` for a turntable on a line input without a phono preamp |
| `--input-gain-db <DB>` | `-24` to `48` |
| `--threshold-db <DB>` | `-72` to `-12`; quieter input counts as no signal |
| `--lead-in-seconds <SECONDS>` | `0` to `120` |
| `--lead-in-offset <SECS>` | `0` to `3600`; Sticker Lock zero point for `abs` only. Values outside the range are limited to the nearest end. `rel` ignores position offsets. |
| `--swap-channels <BOOL>` | `true` / `false` |
| `--on-signal-loss <POLICY>` | `fallback_int`, `hold`, `stop` |
| `--hold-ms <MS>` | `0` to `2000` |
| `--auto-relock <BOOL>` | `true` / `false` |

`dvs telemetry --scope <N>` adds `0` to `512` scope points. Only `--json` prints them. With `--json`, `--watch` prints one JSON document per line.

While a deck is in `abs`, `rel` or `thru`, SLKTR refuses `deck play`, `deck pause` and `deck toggle` for it. In `thru` it also refuses `deck cue` and `deck jump`.

### MIDI controllers (requires SLKTR open)

```powershell
slktr-cli midi ports                      # add --refresh to scan again
slktr-cli midi status
slktr-cli midi set --input auto --output auto --feedback on --soft-takeover on

slktr-cli midi learn start param:deck_a_pitch --timeout 10000
slktr-cli midi learn status
slktr-cli midi learn cancel
slktr-cli midi learn bind param:deck_a_pitch --cc 0 --channel 1 --14bit
slktr-cli midi learn bind action:dvs_mode:a:rel --note 6 --channel 1

slktr-cli midi monitor                    # show each message and what it moves; Ctrl+C stops it
slktr-cli midi monitor --seconds 30

slktr-cli midi preset list
slktr-cli midi preset load "Reloop RP-8000 MK2"
slktr-cli midi preset save "My Club Setup" --overwrite
```

`midi set` needs at least one of `--input <PORT>`, `--output <PORT>`, `--feedback <on|off>` and `--soft-takeover <on|off>`. Use `auto` to let SLKTR choose a port.

`midi monitor` shows each control you move, its value, the setting it is mapped to and the new value. It prints `waiting for pickup` while **PICKUP** holds the control back. It changes nothing. With `--json`, it prints one JSON document per line; each event also has the value before the message.

`midi learn start` returns at once. Move the control, then check `midi learn status`. `--timeout` is `1` to `600000` ms; without it, SLKTR waits until you cancel.

| `midi learn bind <TARGET>` flag | Values |
| --- | --- |
| `--cc <N>`, `--note <N>` or `--pitch-bend` | Give exactly one. Numbers are `0` to `127`. |
| `--channel <N>` | `1` to `16`; any channel if you leave it out |
| `--14bit` | With `--cc` `0` to `31`. The fine half is that number plus 32. Not for a relative encoder. |
| `--relative <ENCODING>` | With `--cc`: `twos_complement`, `binary_offset`, `sign_magnitude` |
| `--sensitivity <FACTOR>` | `0.01` to `10`. Limited to `0.05` to `8` when SLKTR loads the mapping again. |
| `--invert` | Reverses the direction |

A target is `param:<key>` or `action:<name>[:deck[:slot]]`. The keys `echo_time_mode`, `mic_pitch` and `mic_voice_filter` map the echo time mode and the Mic **PITCH** and **VOICE**. Hot cue slots and pads count from 1. The actions are:

- **Decks:** `play_pause`, `deck_play_pause:<a|b>`, `deck_cue:<a|b>`, `deck_a_rewind`, `deck_b_rewind`, `hot_cue:<a|b>:<1-4>`, `deck_fx_hold:<a|b>`, `dvs_mode:<a|b>:<int|abs|rel|thru>`
- **Library:** `crate_prev`, `crate_next`, `crate_load_selected`, `crate_toggle`
- **Other:** `toggle_record`, `add_marker`, `tap_tempo`, `trigger_pad:<1-16>`, `cycle_filter_mode`, `mic_ptt`, `global_stop`

### Recording (requires SLKTR open)

```powershell
slktr-cli record start
slktr-cli record status
slktr-cli record marker "Side B"          # the title is optional
slktr-cli record stop
```

`record status` shows the state, length, size, number of tracks and markers, and the recording time left, for example:

```text
Recording 1:02:34 · 1.4 GB · multitrack · 14 tracks, 2 markers · about 3 hours left
```

| State | Meaning |
| --- | --- |
| `idle` | Nothing is recording. |
| `recording` | A recording is running. |
| `finishing` | The recording stopped. SLKTR is still writing it to the drive. |
| `waiting` | A finished recording waits in SLKTR. Export or delete it there. |
| `saving` | SLKTR is writing the files that you asked for. |

These commands never delete a recording, never save one and never record over one that waits. A marker title can have up to 200 characters. It cannot have control characters, such as tabs or line breaks.

### Equipment tests (requires SLKTR open)

```powershell
slktr-cli test                            # guided: shows your equipment and a menu
slktr-cli test run V2                     # one test, a group (audio, midi, vinyl, library) or all
slktr-cli test run --failed               # or --untested
slktr-cli test list                       # every test and its last result; works with SLKTR closed
slktr-cli test report                     # the report of the latest results; works with SLKTR closed
slktr-cli test restore                    # put back changes from a test that did not finish
```

See [Test Your Equipment](equipment-tests.md) for the guided test and the list of tests. In a script, use one call per step. Each call prints the current step:

```powershell
slktr-cli --json test start A3
slktr-cli --json test view
slktr-cli --json test wait --seconds 20   # until a measurement is done, or the time is up
slktr-cli --json test answer yes --from person
```

`test answer` accepts `next`, `yes`, `no`, `not-sure`, `again`, `back`, `skip`, `stop-waiting` and `note --text "..."`. `--from` is `assistant` unless you set it. A question about what someone hears or sees counts only with `--from person`. Use that only when a person really answered: SLKTR cannot check it.

### Library, crates, and Smart Crates (works with SLKTR closed)

```powershell
slktr-cli library scan "D:\Music"
slktr-cli library analyze                         # new and changed tracks only
slktr-cli library analyze --limit 25              # cap batch size
slktr-cli library search stalag --bpm-min 70 --bpm-max 80 --key 8A --harmonic
slktr-cli library tag "D:\Music\tune.flac" --genre Dub --riddim "Stalag" --add-tag steppers

slktr-cli library health                          # missing files, broken entries, duplicates; changes nothing
slktr-cli library backup "D:\Backups" --zip
slktr-cli library backups "D:\Backups"            # newest first
slktr-cli library restore "D:\Backups\my-backup.zip" --dry-run
slktr-cli library import "D:\Music\rekordbox.xml" --dry-run
slktr-cli library export serato "D:\Music\_Serato_" --crate "Roots" --dry-run

slktr-cli crates list
slktr-cli crates show "Roots"
slktr-cli smart-crates list
slktr-cli smart-crates eval "140 Steppers" --limit 50
```

### Copy crates to a USB drive

Run `slktr-cli usb export --list-drives` to list drives. Check the drive and crate first, then repeat with `--apply` to copy.

```text
slktr-cli usb export E:/ --crate "Roots" --rekordbox --serato
slktr-cli usb export E:/ --crate "Roots" --rekordbox --serato --apply
```

Without `--crate`, the command selects everything. M3U8 is always included. Use `--replace-lists` or `--replace-tracks` only after reviewing changes on the drive. Replacing tracks loses edits made to those copies. Use `--engine-dj` to opt in to experimental Engine DJ export.

The assistant tool `slktr_usb_export` checks first. Its optional `lists` are `rekordbox`, `serato` and `engine_dj`. Copying needs `apply: true`. Replacing changed lists or tracks needs separate permission through `replace_lists` or `replace_tracks`.

The CLI and assistant show this warning when you request Engine DJ, including in a dry run. **Engine DJ is a test. No player has confirmed it yet. Try it before a gig.** SLKTR skips Engine DJ if the drive has a library it did not create.

### Back up, import and export

Use `--dry-run` first. It shows what would change and changes nothing. Then run the same command without it.

| Command | Confirm with | SLKTR must be closed |
| --- | --- | --- |
| `library restore` | `--replace-library` | Yes |
| `library import` | Nothing. It adds and updates, and saves a backup first. | No |
| `library import --mirror` | `--accept-removals N`, where N is `removals` of the dry run. A large removal also needs `--accept-large-removal`. | Yes |
| `library export` | `--replace`, if a file or crate has the same name | No |
| `library export serato --write-cues` | `--accept-file-changes N`, where N is `files` of the dry run | Yes |

- `import` takes the same files and folders as [the import window](library-and-autodj.md#bring-your-crates-from-another-app). `--open-network COMPUTER` lets it open music files on that computer.
- `export` takes `rekordbox`, `serato`, `traktor` or `m3u8`. `--relative` is for `m3u8` only.
- **`--mirror` keeps your own work.** It keeps tracks that you edited or played, or that are in a crate, on a deck or in a library folder.
- **`--write-cues` changes your music files and has no undo.** See [Save cues in your music files](library-and-autodj.md#save-cues-in-your-music-files).

## JSON-RPC IPC methods (42)

`slktr-cli` and `slktr-mcp` talk to the running app with JSON-RPC 2.0. The app handles **42** command methods. `auth.hello` is a separate handshake for a TCP connection and is not counted among the 42. Parameters reject unknown fields (`-32602`). App errors use `-32000` (refused by the current state), `-32001` (timed out), `-32002` (server busy), `-32003` (bad token) and `-32004` (app closing).

| Area | Method | Params | Result and notes |
| --- | --- | --- | --- |
| App | `app.ping` | `{}` | `{ version, pid }`; answered without the UI thread. |
| App | `app.status` | `{}` | App mode, `tooltip_mode`, `locale`, `audio_running`, `master_deck`, `crossfader`, both decks, `built`, `recording`, `auto_dj`, `enter_deck`, `cue_split`, and `mic`, `fx`, `audio` and cached `update` summaries. |
| App settings | `app.settings` | `{}` | `{ tooltip_mode, locale, isolator_mode }` (`tooltip_mode`: `detailed`, `simple`, `off`; `locale`: `en`, `es`; `isolator_mode`: `sound_system`, `club`, `standard`). |
| App settings | `app.set` | `{ tooltip_mode?, locale?, isolator_mode? }` | At least one field. Applies and saves at once, then returns the resulting settings. |
| Updates | `update.status` | `{}` | `current_version`, `latest_version`, `release_url`, `update_available`, `checking`, `last_checked_unix`, `check_for_updates`. |
| Updates | `update.check` | `{}` | Starts a background check and returns at once with `checking: true`. Follow it with `update.status`. |
| Decks | `deck.status` | `{ deck: "a" \| "b" }` | Deck state, `load_error` after a failed load, a `dvs` summary (chosen and effective mode, lock, RIAA) and a `mixer` summary (`gain_db`, `volume_db`, `bands`, `headphone_cue`, `live`) when reported. |
| Decks | `deck.load` | `{ deck, path_key_or_path }` | 30 s timeout. Loads paused, waits for decode, returns `{}` or a decode error. Refuses playing or LIVE decks. |
| Decks | `deck.play`, `deck.pause`, `deck.toggle_play`, `deck.cue` | `{ deck }` | `{}` when accepted. Refused for play, pause and toggle outside `int`; cue also refused in `thru`. |
| Decks | `deck.beat_jump` | `{ deck, beats }` | `beats` must not be 0; negative jumps back. `{}` when accepted. |
| Decks | `deck.instant_double` | `{ from_deck, to_deck }` or `{ target_deck }` | `{}` when accepted. |
| Library | `library.reload` | `{}` | 20 s timeout. Re-reads `library.db` and returns `tracks`, `crates` and `smart_crates` counts. |
| Mic | `mic.status` | `{}` | Mic state, capture status, talkover, `pitch_st`, `voice_filter` and live levels. |
| Mic | `mic.set` | Partial `MicSetParams` | At least one field, including `pitch_st` (`-12` to `12`) and `voice_filter` (`0` to `1`); validates ranges and returns the resulting Mic status. |
| FX | `fx.status` | `{}` | Tape Echo (with `echo.echo_time_mode`), Reverb, master return and per-source sends. |
| FX | `fx.set` | Partial `FxSetParams` | At least one field, including `echo_time_mode` (`"tape"` or `"clean"`); validates ranges and returns the resulting FX status. |
| Audio | `audio.devices` | `{ refresh?: bool }` | 10 s timeout. `refresh` starts a background scan and returns at once with `generation` and the cached `devices`. Call again for the finished list. |
| Audio | `audio.status` | `{}` | Streams, routing, `system_default`, hot-plug state, `xruns`, `device_generation` and optional `last_error`. `xruns` counts output dropouts since SLKTR started. On Windows it works with ASIO and normal devices; with System Default it is a minimum. |
| Audio | `audio.set` | Partial `AudioSetParams` | 15 s timeout. Fields: `output_device`, `sample_rate`, `buffer_frames`, `master_pair`, `cue_pair`, `cue_device`, `booth_pair`, `booth_device`, `booth_gain_db`, input devices and pairs for decks A/B and Mic, and `force`. At least one setting besides `force`. Refuses changes that would interrupt a playing deck unless `force: true`. `sample_rate` accepts `44100` or `48000`, and a rate change is refused while a recording is running. |
| DVS | `dvs.status` | `{}` | `{ dvs_enabled, deck_a, deck_b }`. Each deck includes mode, effective mode, format, RIAA, gain, threshold, `lead_in_seconds`, `lead_in_offset_secs`, channel swap, signal-loss policy, hold time, auto-relock, lock state, signal quality and calibration state. |
| DVS | `dvs.set` | `{ deck, ... }` | At least one setting besides `deck`. `dvs_enabled` applies to the whole app; `false` returns both decks to `int`. A mode other than `int` is rejected while DVS is off unless the same call sets `dvs_enabled: true`. `lead_in_offset_secs` is `0` to `3600` (values outside the range are limited to the nearest end) and affects ABS only. Returns the deck's status. |
| DVS | `dvs.calibrate` | `{ deck, action?: "start" \| "cancel" \| "reset" }` | Returns at once; follow progress with `dvs.status`. |
| DVS | `dvs.telemetry` | `{ deck, scope_points?: 0..512 }` | Snapshot with levels, RPM, rate, pitch, `timecode_seconds` (after lead-in and Sticker Lock offsets), `raw_timecode_seconds`, phase, dropped frames, relocks and up to 512 scope points. |
| MIDI | `midi.ports` | `{ refresh?: bool }` | Input and output port names. |
| MIDI | `midi.status` | `{}` | Connected and wanted ports, feedback, soft takeover, active preset, binding and LED rule counts, dropped messages and learn state. |
| MIDI | `midi.set` | Partial `MidiSetParams` | At least one of `input_port`, `output_port`, `feedback_enabled`, `soft_takeover`. |
| MIDI | `midi.monitor` | `{ after?: number }` | `{ latest, missed, events }`. Leave out `after` to start, then pass `latest` each time. Keeps the last 256 messages, and records only for 10 seconds after each call. |
| MIDI | `midi.targets` | `{}` | What the active mapping can move: `source`, `target` and `relative` for each control. |
| MIDI | `midi.learn_start` | `{ target, timeout_ms? }` | Returns at once; follow with `midi.learn_status`. |
| MIDI | `midi.learn_cancel` | `{}` | Stops waiting for a control. |
| MIDI | `midi.learn_bind` | `{ target, cc \| note \| pitch_bend, ... }` | Exactly one source, plus optional `channel`, `fourteen_bit`, `relative`, `sensitivity` and `invert`. |
| MIDI | `midi.learn_status` | `{}` | Learn state, armed target and last mapping. |
| MIDI | `midi.preset_list` | `{}` | Active preset and the available presets with binding and LED counts. |
| MIDI | `midi.preset_load` | `{ name }` | Replaces the active mapping with a preset. |
| MIDI | `midi.preset_save` | `{ name, overwrite?: bool }` | Saves the active mapping as a preset; refuses to replace one unless `overwrite` is true. |
| Recording | `record.start`, `record.stop` | `{}` | Starts or stops a recording and returns the same result as `record.status`. |
| Recording | `record.status` | `{}` | `state` (`idle`, `recording`, `finishing`, `waiting`, `saving`), `seconds`, `bytes`, `multitrack`, `tracks`, `markers`, `lost_seconds`, `free_bytes` and `minutes_left` (the last two can be `null`). |
| Recording | `record.marker` | `{ title?: string }` | Marks the running recording. Returns `number` and `seconds`. The title can have up to 200 characters and no control characters. |

The `record.*` methods never delete a recording, never save one and never record over one that waits. `waiting` means that a finished recording waits in SLKTR for you to export or delete it.

## Opt-in TCP IPC setup

By default, SLKTR uses a local per-user pipe/socket with no open network port. To control SLKTR from WSL2 or another trusted machine on your LAN:

1. Set `SLKTR_IPC_TCP` to `ip:port` and `SLKTR_IPC_TOKEN` to a long shared secret before launching **both** SLKTR and `slktr-cli` / `slktr-mcp`.
2. A token is mandatory for any address other than loopback (`127.0.0.1` or `::1`).
3. **Security warning:** TCP IPC is unencrypted. Use it only on a trusted network and never expose the port to the internet.

## AI assistants (`slktr-mcp`)

`slktr-mcp` runs over stdio. Add it to your MCP client configuration using the path where you extracted SLKTR:

```json
{
  "mcpServers": {
    "slktr": {
      "command": "C:\\Tools\\SLKTR\\slktr-mcp.exe"
    }
  }
}
```

### MCP resources (read-only snapshots)

| URI | Contents |
| --- | --- |
| `slktr://status` | `{"running": true, ...}` with both decks, mixer, tooltip mode, app language, Mic, FX, audio and cached update summaries—or cleanly `{"running": false}` when SLKTR is closed or shutting down. |
| `slktr://crates` | Static crates and their track counts. |
| `slktr://smart-crates` | Smart Crates, their rules, and live matching track counts. |

### MCP tools (58 total)

Every tool validates arguments strictly (unknown keys are refused) and declares read/change/overwrite annotations.

| Category | Tools |
| --- | --- |
| **App status & settings** | `slktr_status`, `slktr_app_settings`, `slktr_app_set` |
| **Updates** | `slktr_update_status`, `slktr_update_check` |
| **Decks** | `slktr_deck_status`, `slktr_deck_load`, `slktr_deck_transport`, `slktr_deck_beat_jump`, `slktr_deck_instant_double` |
| **Mic Channel** | `slktr_mic_status`, `slktr_mic_set` |
| **Sound System FX Rack** | `slktr_fx_status`, `slktr_fx_set` |
| **Audio devices & routing** | `slktr_audio_devices`, `slktr_audio_status`, `slktr_audio_set` |
| **DVS timecode** | `slktr_dvs_status`, `slktr_dvs_set`, `slktr_dvs_calibrate`, `slktr_dvs_telemetry` |
| **MIDI ports & settings** | `slktr_midi_ports`, `slktr_midi_status`, `slktr_midi_set`, `slktr_midi_monitor` |
| **MIDI Learn** | `slktr_midi_learn_start`, `slktr_midi_learn_cancel`, `slktr_midi_learn_bind`, `slktr_midi_learn_status` |
| **MIDI presets** | `slktr_midi_preset_list`, `slktr_midi_preset_load`, `slktr_midi_preset_save` |
| **Recording** | `slktr_record_start`, `slktr_record_stop`, `slktr_record_status`, `slktr_record_marker` |
| **Equipment tests** | `slktr_test_list`, `slktr_test_start`, `slktr_test_view`, `slktr_test_answer`, `slktr_test_wait`, `slktr_test_finish` |
| **Library** | `slktr_library_search`, `slktr_library_tag`, `slktr_library_scan`, `slktr_library_analyze`, `slktr_library_health`, `slktr_library_backup`, `slktr_library_backups`, `slktr_library_restore`, `slktr_library_import`, `slktr_library_export`, `slktr_usb_export` |
| **Crates & Smart Crates** | `slktr_crates_list`, `slktr_crates_show`, `slktr_smart_crates_list`, `slktr_smart_crates_eval`, `slktr_smart_crates_save` |

### Safeguards and background tools

- `slktr_app_settings` reads `tooltip_mode`, `locale` and `isolator_mode`; `slktr_app_set` needs at least one of `tooltip_mode` (`detailed`, `simple`, `off`), `locale` (`en`, `es`) or `isolator_mode` (`sound_system`, `club`, `standard`), applies the change at once, saves it to `settings.json` and returns the resulting settings. `slktr_status` also reports `tooltip_mode` and `locale`.
- `slktr_update_status` reads the last known update result. `slktr_update_check` starts a background check and returns at once; follow it with `slktr_update_status` until `checking` is false. The check reads `https://slktr.app/latest.json` first and falls back to the GitHub Releases API; `SLKTR_UPDATE_URL` can override the source (must be `https://`, disables the fallback). Results are cached for 24 hours in `update_check.json`; failures are silent. Neither tool downloads or installs anything.
- `slktr_audio_devices` returns the cached device list and starts a background scan when `refresh` is true; call it again to see the finished list. `slktr_audio_status` reports `device_generation` so callers can tell when the list changed.
- `slktr_deck_load` waits for decode completion and returns decode failures directly (`isError: true`) without replacing the active track, and exposes `load_error` in `slktr_deck_status`.
- `slktr_library_analyze` never redoes the whole library at once; it only re-analyzes named tracks when `redo: true` is explicitly passed.
- `slktr_library_health` changes nothing. It returns the counts and the first 50 paths of each result.
- `slktr_library_backups` lists the newest 20 backups beside the library and in the folders it is given.
- `slktr_library_backup`, `slktr_library_restore`, `slktr_library_import` and `slktr_library_export` change nothing without `apply: true`. The first call shows what would happen, so the assistant can ask you. Restoring, removing, replacing and changing music files each need their own confirmation. Restore, `mirror` and `write_cues` also need SLKTR to be closed.
- `slktr_library_import` with `mirror` keeps tracks that you edited or played, or that are in a crate, on a deck or in a library folder. It needs `accept_removals` equal to `removals` of the call without `apply`. If `large_removal` is true, it also needs `accept_large_removal` after a second question.
- `slktr_library_export` with `write_cues` needs `accept_file_changes` equal to `cues.files` of the call without `apply`.
- `slktr_mic_set` and `slktr_fx_set` validate all ranges atomically before applying changes and return the updated status.
- `slktr_mic_set` takes `pitch_st` and `voice_filter`, and `slktr_fx_set` takes `echo_time_mode` (`tape` or `clean`). The status tools report them.
- `slktr_audio_set` refuses routing changes that would interrupt a playing deck, including a deck on **LIVE**, in `THRU` or moved by timecode. `force: true` applies the change anyway, so use it only when the user agrees. A change to the booth gain alone always applies. Applying a change fades active outputs over 8 ms to prevent clicks. `sample_rate` accepts `44100` or `48000`; a rate change is refused while a recording is running. If the device does not support the chosen rate, SLKTR runs at the other rate and keeps the choice.
- `slktr_dvs_set` requires at least one setting besides `deck`. DVS is off by default; a mode other than `int` is rejected unless `dvs_enabled` is true (send `dvs_enabled: true` in the same call to turn it on and choose a mode together). `lead_in_offset_secs` sets the Sticker Lock zero point (`0` to `3600`; values outside the range are limited to the nearest end) for ABS only.
- `slktr_dvs_calibrate` and `slktr_midi_learn_start` return at once. Follow them with `slktr_dvs_status` and `slktr_midi_learn_status`.
- `slktr_midi_preset_load` replaces the current mapping. Save it first with `slktr_midi_preset_save`, which refuses to replace a saved preset unless `overwrite` is `true`.
- The `slktr_test_*` tools guide a person through the [equipment tests](equipment-tests.md), one step per call. Every change needs the person's agreement, and every question about what they hear or see needs their answer. If the assistant answers by itself, the test can end as "not sure" at most. SLKTR cannot prove who answered, so this depends on the assistant to be honest. `slktr_test_finish` puts back what the test changed and returns the report.
- The `slktr_record_*` tools never delete a recording, never save one and never record over one that waits. If a recording waits, only you can export or delete it, in SLKTR.
- `slktr_midi_monitor` only reads. It returns the messages that arrived since the last call.

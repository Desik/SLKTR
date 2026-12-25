---
title: CLI and MCP Reference
description: Control SLKTR decks, Mic Channel, FX Rack, audio routing, DVS, MIDI and library via slktr-cli, JSON-RPC IPC, and slktr-mcp.
order: 4
---

# CLI and MCP Reference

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
| `1` | File, library, analysis, or connection error |
| `2` | Invalid arguments or connection settings (including `mic set`, `fx set`, `audio set`, `dvs set` or `midi set` with nothing to change) |
| `3` | SLKTR is not running, or is still starting |
| `4` | SLKTR refused the command, timed out, was busy, or rejected the token |

## `slktr-cli` command reference

### App and decks (requires SLKTR open)

```powershell
slktr-cli ping
slktr-cli status                          # app, both decks, Mic, FX, audio and cached update summaries
slktr-cli update                          # show cached update status
slktr-cli update --check                  # trigger a fresh GitHub Releases check now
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

### Mic Channel (requires SLKTR open)

```powershell
slktr-cli mic status
slktr-cli mic set --enabled true --gain 0 --hpf 90 --eq-low -2 --eq-high 3
slktr-cli mic set --talkover true --talkover-depth -12 --talkover-threshold -28
slktr-cli mic set --echo-send 0.35 --reverb-send 0.25 --mute false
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

### Sound System FX Rack (requires SLKTR open)

```powershell
slktr-cli fx status
slktr-cli fx set --echo-enabled true --echo-sync true --echo-division 1/8d --echo-feedback 0.65
slktr-cli fx set --echo-saturation 0.4 --echo-ping-pong true --echo-to-reverb 0.35
slktr-cli fx set --reverb-enabled true --reverb-kind spring --reverb-decay 0.7 --reverb-pre-delay 18
slktr-cli fx set --return-hpf 90 --return-level 0.9 --return-kill false
slktr-cli fx set --deck-a-echo 0.5 --deck-a-reverb 0.25 --siren-echo 0.6
```

| Group | Flags and valid ranges |
| --- | --- |
| **Tape Echo** | `--echo-enabled <BOOL>`, `--echo-time <MS>` (`20..2000`), `--echo-sync <BOOL>`, `--echo-division <1/4\|1/8d\|1/8>`, `--echo-feedback <GAIN>` (`0..1.05`), `--echo-tone <GAIN>` (`0..1`), `--echo-filter <HZ>` (`20..20000`), `--echo-saturation <GAIN>` (`0..1`), `--echo-ping-pong <BOOL>`, `--echo-to-reverb <GAIN>` (`0..1`), `--echo-return <GAIN>` (`0..1.5`) |
| **Reverb** | `--reverb-enabled <BOOL>`, `--reverb-kind <spring\|room>`, `--reverb-decay <GAIN>` (`0..1`), `--reverb-damping <GAIN>` (`0..1`), `--reverb-tone <GAIN>` (`0..1`), `--reverb-pre-delay <MS>` (`0..120`), `--reverb-return <GAIN>` (`0..1.5`) |
| **Master Return** | `--return-level <GAIN>` (`0..1`), `--return-hpf <HZ>` (`20..600`), `--return-kill <BOOL>` |
| **Per-Source Sends** | `--deck-a-echo`, `--deck-a-reverb`, `--deck-b-echo`, `--deck-b-reverb`, `--mic-echo`, `--mic-reverb`, `--siren-echo`, `--siren-reverb` (all `0..1`) |

### Audio devices and routing (requires SLKTR open)

```powershell
slktr-cli audio devices                   # names, IDs, channels, rates and buffer sizes
slktr-cli audio devices --refresh         # scan the hardware again
slktr-cli audio status
slktr-cli audio set --output "My Interface" --master 1/2 --cue 3/4 --booth 5/6
slktr-cli audio set --buffer 256 --booth-gain-db -6
slktr-cli audio set --deck-a-in-device "My Interface" --deck-a-in 1/2
slktr-cli audio set --cue off
```

`audio set` needs at least one setting besides `--force`. A device is an ID or a name from `audio devices`. Use the ID if two devices share a name. A pair is `1/2`, `3/4`, `5/6` and so on.

| Flag | Values |
| --- | --- |
| `--output <DEV>` | Main output device, or `default` for the system default |
| `--rate <HZ>` | Only `48000` is accepted |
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

DVS is off by default (`dvs_enabled: false`). Turn it on in the General menu or with `--dvs-enabled true` before switching a deck out of `int` or starting calibration.

```powershell
slktr-cli dvs status
slktr-cli dvs set a --dvs-enabled true    # enable DVS across the app (false returns both decks to int)
slktr-cli dvs mode a rel                  # int, abs, rel or thru
slktr-cli dvs set a --format serato_vinyl_a --riaa true --input-gain-db 12
slktr-cli dvs set a --on-signal-loss hold --hold-ms 500 --auto-relock true
slktr-cli dvs calibrate a                 # start, cancel or reset; start is the default
slktr-cli dvs telemetry a --watch         # about ten lines a second; Ctrl+C stops it
slktr-cli --json dvs telemetry a --scope 256
```

`dvs calibrate` returns at once. Play the record at normal speed and follow the progress with `dvs status`. See [Hardware I/O and DVS](hardware-io-and-dvs.md) for setup and the [known limits in 0.2.0](hardware-io-and-dvs.md#known-limits-in-020).

| `dvs set <a\|b>` flag | Values |
| --- | --- |
| `--dvs-enabled <BOOL>` | `true` / `false`; turns DVS on or off across the app (turning off returns both decks to `int`) |
| `--mode <MODE>` | `int`, `abs`, `rel`, `thru` |
| `--format <FORMAT>` | `serato_vinyl_a`, `serato_vinyl_b`, `serato_cd`, `traktor_vinyl_a`, `traktor_vinyl_b`, `traktor_mk2`, `mixvibes_vinyl` |
| `--riaa <BOOL>` | `true` for a turntable on a line input without a phono preamp |
| `--input-gain-db <DB>` | `-24` to `48` |
| `--threshold-db <DB>` | `-72` to `-12`; quieter input counts as no signal |
| `--lead-in-seconds <SECONDS>` | `0` to `120` |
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

slktr-cli midi preset list
slktr-cli midi preset load "Reloop RP-8000 MK2"   # provisional: check it on your hardware
slktr-cli midi preset save "My Club Setup" --overwrite
```

`midi set` needs at least one of `--input <PORT>`, `--output <PORT>`, `--feedback <on|off>` and `--soft-takeover <on|off>`. Use `auto` to let SLKTR choose a port.

`midi learn start` returns at once. Move the control, then check `midi learn status`. `--timeout` is `1` to `600000` ms; without it, SLKTR waits until you cancel.

| `midi learn bind <TARGET>` flag | Values |
| --- | --- |
| `--cc <N>`, `--note <N>` or `--pitch-bend` | Give exactly one. Numbers are `0` to `127`. |
| `--channel <N>` | `1` to `16`; any channel if you leave it out |
| `--14bit` | With `--cc` `0` to `31`. The fine half is that number plus 32. Not for a relative encoder. |
| `--relative <ENCODING>` | With `--cc`: `twos_complement`, `binary_offset`, `sign_magnitude` |
| `--sensitivity <FACTOR>` | `0.01` to `10`. Limited to `0.05` to `8` when SLKTR loads the mapping again. |
| `--invert` | Reverses the direction |

A target is `param:<key>` or `action:<name>[:deck[:slot]]`. Hot cue slots and pads count from 1. The actions are:

- **Decks:** `play_pause`, `deck_play_pause:<a|b>`, `deck_cue:<a|b>`, `deck_a_rewind`, `deck_b_rewind`, `hot_cue:<a|b>:<1-4>`, `deck_fx_hold:<a|b>`, `dvs_mode:<a|b>:<int|abs|rel|thru>`
- **Library:** `crate_prev`, `crate_next`, `crate_load_selected`, `crate_toggle`
- **Other:** `toggle_record`, `tap_tempo`, `trigger_pad:<1-16>`, `cycle_filter_mode`, `mic_ptt`, `global_stop`

### Library, crates, and Smart Crates (works with SLKTR closed)

```powershell
slktr-cli library scan "D:\Music"
slktr-cli library analyze                         # new and changed tracks only
slktr-cli library analyze --limit 25              # cap batch size
slktr-cli library search stalag --bpm-min 70 --bpm-max 80 --key 8A --harmonic
slktr-cli library tag "D:\Music\tune.flac" --genre Dub --riddim "Stalag" --add-tag steppers

slktr-cli crates list
slktr-cli crates show "Roots"
slktr-cli smart-crates list
slktr-cli smart-crates eval "140 Steppers" --limit 50
```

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
| `slktr://status` | `{"running": true, ...}` with both decks, mixer, Mic, FX, audio and cached update summaries—or cleanly `{"running": false}` when SLKTR is closed or shutting down. |
| `slktr://crates` | Static crates and their track counts. |
| `slktr://smart-crates` | Smart Crates, their rules, and live matching track counts. |

### MCP tools (38 total)

Every tool validates arguments strictly (unknown keys are refused) and declares read/change/overwrite annotations.

| Category | Tools |
| --- | --- |
| **Live app & decks** | `slktr_status`, `slktr_update_status`, `slktr_update_check`, `slktr_deck_status`, `slktr_deck_load`, `slktr_deck_transport`, `slktr_deck_beat_jump`, `slktr_deck_instant_double` |
| **Mic Channel** | `slktr_mic_status`, `slktr_mic_set` |
| **Sound System FX Rack** | `slktr_fx_status`, `slktr_fx_set` |
| **Audio devices & routing** | `slktr_audio_devices`, `slktr_audio_status`, `slktr_audio_set` |
| **DVS timecode** | `slktr_dvs_status`, `slktr_dvs_set`, `slktr_dvs_calibrate`, `slktr_dvs_telemetry` |
| **MIDI ports & settings** | `slktr_midi_ports`, `slktr_midi_status`, `slktr_midi_set` |
| **MIDI Learn** | `slktr_midi_learn_start`, `slktr_midi_learn_cancel`, `slktr_midi_learn_bind`, `slktr_midi_learn_status` |
| **MIDI presets** | `slktr_midi_preset_list`, `slktr_midi_preset_load`, `slktr_midi_preset_save` |
| **Library** | `slktr_library_search`, `slktr_library_tag`, `slktr_library_scan`, `slktr_library_analyze` |
| **Crates & Smart Crates** | `slktr_crates_list`, `slktr_crates_show`, `slktr_smart_crates_list`, `slktr_smart_crates_eval`, `slktr_smart_crates_save` |

### Safeguards

- `slktr_deck_load` waits for decode completion and returns decode failures directly (`isError: true`) without replacing the active track, and exposes `load_error` in `slktr_deck_status`.
- `slktr_library_analyze` never redoes the whole library at once; it only re-analyzes named tracks when `redo: true` is explicitly passed.
- `slktr_mic_set` and `slktr_fx_set` validate all ranges atomically before applying changes and return the updated status.
- `slktr_audio_set` refuses routing changes that would interrupt a playing deck, including a deck on **LIVE**, in `THRU` or moved by timecode. `force: true` applies the change anyway, so use it only when the user agrees. A change to the booth gain alone always applies.
- `slktr_dvs_calibrate` and `slktr_midi_learn_start` return at once. Follow them with `slktr_dvs_status` and `slktr_midi_learn_status`.
- `slktr_midi_preset_load` replaces the current mapping. Save it first with `slktr_midi_preset_save`, which refuses to replace a saved preset unless `overwrite` is `true`.

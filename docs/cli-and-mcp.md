---
title: CLI and MCP Reference
description: Control SLKTR decks, Mic Channel, Sound System FX Rack, and library via slktr-cli, JSON-RPC IPC, and slktr-mcp.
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
| `2` | Invalid arguments or connection settings (including empty `mic set` / `fx set`) |
| `3` | SLKTR is not running, or is still starting |
| `4` | SLKTR refused the command, timed out, was busy, or rejected the token |

## `slktr-cli` command reference

### App and decks (requires SLKTR open)

```powershell
slktr-cli ping
slktr-cli status                          # app, both decks, Mic and FX summaries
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
| `slktr://status` | `{"running": true, ...}` with both decks, mixer, Mic, and FX summaries—or cleanly `{"running": false}` when SLKTR is closed or shutting down. |
| `slktr://crates` | Static crates and their track counts. |
| `slktr://smart-crates` | Smart Crates, their rules, and live matching track counts. |

### MCP tools (19 total)

Every tool validates arguments strictly (unknown keys are refused) and declares read/change/overwrite annotations.

| Category | Tools |
| --- | --- |
| **Live app & decks** | `slktr_status`, `slktr_deck_status`, `slktr_deck_load`, `slktr_deck_transport`, `slktr_deck_beat_jump`, `slktr_deck_instant_double` |
| **Mic Channel** | `slktr_mic_status`, `slktr_mic_set` |
| **Sound System FX Rack** | `slktr_fx_status`, `slktr_fx_set` |
| **Library** | `slktr_library_search`, `slktr_library_tag`, `slktr_library_scan`, `slktr_library_analyze` |
| **Crates & Smart Crates** | `slktr_crates_list`, `slktr_crates_show`, `slktr_smart_crates_list`, `slktr_smart_crates_eval`, `slktr_smart_crates_save` |

### Safeguards

- `slktr_deck_load` waits for decode completion and returns decode failures directly (`isError: true`) without replacing the active track, and exposes `load_error` in `slktr_deck_status`.
- `slktr_library_analyze` never redoes the whole library at once; it only re-analyzes named tracks when `redo: true` is explicitly passed.
- `slktr_mic_set` and `slktr_fx_set` validate all ranges atomically before applying changes and return the updated status.

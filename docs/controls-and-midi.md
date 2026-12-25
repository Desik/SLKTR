---
title: Controls, MIDI and Presets
description: Keyboard shortcuts, mouse wheel tuning, momentary HeldControls safety, MIDI Learn, and FX-scoped preset recall.
order: 3
---

# Controls, MIDI and Presets

SLKTR is built for live hands-on control across keyboard, mouse wheel, pointer, and MIDI hardware, with safeguards so momentary controls never get stuck on.

## Keyboard shortcuts

### Deck A and Deck B

| Action | Deck A | Deck B |
| --- | --- | --- |
| Play or pause | `Space` | `K` |
| Toggle sub, bass, mids, or tops | `1` `2` `3` `4` | `5` `6` `7` `8` |
| Momentary band kill (hold) | `Z` `X` `C` `V` | `Shift` + `Z` `X` `C` `V` |
| Set cue / jump to cue | `A` / `G` | `H` / `J` |
| Loop | `L` | `O` |
| Beat jump back / forward | `Ctrl`/`Cmd` + `←` / `→` | `Ctrl`/`Cmd` + `Shift` + `←` / `→` |
| Instant Double onto other deck | `Alt` + `→` | `Alt` + `←` |
| Nudge slower / faster | `[` / `]` | `-` / `=` |
| Vinyl backspin | `P` | `Shift` + `P` |
| Quantized opposite-deck handoff | `F3` | `F4` |

### Shared console controls

| Action | Keys |
| --- | --- |
| Echo / Reverb punch (hold) | `D` / `F` |
| Tap tempo / hold Dub Siren | `B` / `S` |
| Sampler pads 1–8 / 9–16 | `Q W E R T Y U I` / `Shift` + `Q–I` |
| Start/stop recording | `M` |
| Toggle Library | `Tab` |
| Switch 1-Deck / 2-Deck layout | `\` |
| Cycle visual skin | `/` |
| Global Stop / Panic (asks confirmation) | `Shift` + `Backspace` |

Shortcuts are automatically ignored while you type in search boxes, Smart Crate editors, or tag dialogs.

## Mouse wheel control

Every knob and fader—including the crossfader, isolator faders, Mic strip controls, and Sound System FX Rack knobs—supports mouse wheel adjustment:

- **Normal scroll:** moves `2%` of full travel per notch.
- **Fine scroll (`Shift` + wheel):** moves `0.2%` per notch.
- **Mic HPF special step:** scrolling up from `OFF` (`0 Hz`) steps straight to `20 Hz`, and scrolling down below `20 Hz` snaps cleanly back to `OFF`.
- **Event safety:** wheel events are consumed by the control under the cursor, clamped to its valid range, and ignored while a modal is open, `RESET LIBRARY` is armed, or **MIDI LEARN** is active.

## Momentary controls (`HeldControls`)

All momentary performance actions share one unified hold table across keyboard, pointer, and MIDI:

- **Echo Punch** and **Reverb Punch**
- **Dub Siren** trigger (holding plays it; with **LATCH** on, each press toggles it identically across keyboard, MIDI, and UI)
- **Pitch Nudge** (Deck A and B)
- **Momentary Band Kills** (Sub, Bass, Mids, Tops on Deck A and B)
- **Deck A / B FX HOLD** paddles
- **Mic Push-to-Talk (`PTT`)**

A control stays active only while at least one source holds it. SLKTR automatically releases active holds on:

- Window focus loss (such as `Alt+Tab`)
- Opening a modal or toggling **MIDI LEARN**
- Modifier key changes
- MIDI controller unplug or rescan
- **Global Stop / Panic**
- Loading a Sound Preset (releases `PTT` cleanly)

## MIDI Learn and mappings

SLKTR maps controllers using **MIDI mapping schema 2**, which records the MIDI channel (`1–16`) alongside the CC or Note number (older channel-agnostic profiles still load).

1. Click **MIDI LEARN** in the top utility bar.
2. Click any on-screen knob, fader, switch, or momentary button (including all Mic and Sound System FX Rack controls, `MicPtt`, `DeckFxHold`, hot cues, and `global_stop`).
3. Move a hardware knob/fader or press a pad. The footer changes from **WAITING** to **MAPPED** with the channel and message number.
4. Press `Backspace`/`Delete` or click **CLEAR** in the learn bar to remove bindings for the selected target.
5. Turn **MIDI LEARN** off when done.

### Mapping behavior and storage

- **Live testing:** While Learn is active, incoming messages still drive already-mapped controls so you can verify feel immediately.
- **Controller hygiene:** Paired 14-bit CC LSB messages are filtered out automatically, and physical center detent (`CC 64`) maps to exact center on bipolar controls.
- **Momentary MIDI actions:** `DeckFxHold` and `MicPtt` press on Note On or `CC >= 64`, and release on Note Off (`velocity 0`) or `CC < 64`.
- **Auto-save locations:**
  - Windows: `%APPDATA%\SLKTR\mapping.json`
  - macOS: `~/Library/Application Support/SLKTR/mapping.json`
  - Linux: `$XDG_CONFIG_HOME/slktr/mapping.json` (or `~/.config/slktr/mapping.json`)
- Use **RESCAN** in the footer to reconnect a controller that was plugged in after launch.

### New v0.1.9 learnable parameters (`ParamId::COUNT = 234`)

- **Mic Channel (`216–226`):** `mic_enabled`, `mic_gain`, `mic_hpf`, `mic_eq_low`, `mic_eq_high`, `mic_mute`, `mic_talkover_enabled`, `mic_talkover_depth`, `mic_talkover_threshold`, `mic_echo_send`, `mic_reverb_send`, plus momentary action `MicPtt`.
- **Sound System FX Rack (`227–233`):** `echo_ping_pong`, `echo_saturation`, `echo_to_reverb_send`, `reverb_pre_delay`, `fx_return_hpf`, `fx_return_level`, `fx_return_kill`.

## Sound Presets and recall scoping

Sound Presets are **FX-scoped** so you can switch dub setups mid-set without disturbing your mix:

- **What presets recall:** Tape Echo, Spring/Room Reverb, Sound System FX Rack return settings, Dub Filter, Dub Siren, Colour Filter, Bus Glue, per-deck/per-pad FX sends, and Mic Channel DSP/send settings (gain, HPF, 2-band EQ, mute, talkover settings, and Mic echo/reverb sends).
- **What presets leave untouched:** Deck tracks, transport, cues, loops, pitch/sync/key-lock, 4-band isolators, crossfader, master gain, limiter, headphone monitoring, and **`MIC_ENABLED`**.
- **Silent-Mic safety:** Because `MIC_ENABLED` is excluded from preset recall, an `OFF` Mic stays silent when you load a preset, and any held `PTT` is released.
- **Device persistence:** Your chosen Mic input device is saved in `settings.json`, independent of Sound Presets.

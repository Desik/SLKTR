---
title: Controls, MIDI and Presets
description: Keyboard shortcuts, mouse wheel tuning, tooltips and language, momentary HeldControls safety, MIDI Learn, controller presets and lights, and FX-scoped preset recall.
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

## Tooltips and language

Hover over a control for 400 ms to show its tooltip. Tooltips close at once when you click, drag, scroll or press a key. Each tooltip can show the control's name, a short explanation and its shortcut.

Open the top-left menu (`☰`) and use these rows under **GENERAL**:

- **TOOLTIPS** chooses the detail level: **DETAILED** (name, explanation and shortcut), **SIMPLE** (name and shortcut only), or **OFF**.
- **LANGUAGE** chooses the tooltip language: **EN** (English) or **ES** (Spanish).

Both choices are saved in `settings.json` and take effect at once. Only tooltip text is translated; the rest of the interface and hardware faceplate labels stay in English, and shortcuts keep the same keys in both languages.

From a terminal or an AI assistant, use the same settings:

```powershell
slktr-cli settings status
slktr-cli settings set --tooltip-mode detailed --locale es
```

The JSON-RPC methods are `app.settings` and `app.set`, and the MCP tools are `slktr_app_settings` and `slktr_app_set`. `app.status` and `slktr_status` report `tooltip_mode` and `locale` too.

## Mouse wheel control

Every knob and fader—including the crossfader, isolator faders, Mic strip controls, and Sound System FX Rack knobs—supports mouse wheel adjustment:

- **Normal scroll:** moves `2%` of full travel per notch.
- **Fine scroll (`Shift` + wheel):** moves `0.2%` per notch.
- **Mic HPF special step:** scrolling up from `OFF` (`0 Hz`) steps straight to `20 Hz`, and scrolling down below `20 Hz` snaps cleanly back to `OFF`.
- **Event safety:** wheel events are consumed by the control under the cursor, kept within its valid range, and ignored while a modal is open, `RESET LIBRARY` is armed, or **MIDI LEARN** is active.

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

## MIDI controllers

SLKTR connects to a MIDI controller by itself and checks every two seconds for one that was plugged in or removed. It prefers Akai MIDI Mix, other Akai and Reloop ports, then takes the first port it finds.

To choose a port yourself, use the names from `slktr-cli midi ports`:

```powershell
slktr-cli midi set --input "My Controller" --output "My Controller"
slktr-cli midi set --input auto --output auto
```

**RESCAN DEVICES** in the header menu reconnects the controller input at once.

### MIDI Learn

1. Click **MIDI LEARN** in the top utility bar. The learn bar opens.
2. Click an on-screen control. This includes the Mic and FX controls, hot cues, `INT`/`ABS`/`REL`/`THRU`, and `global_stop`.
3. Move a hardware knob or fader, or press a button. The learn bar changes from **WAITING** to **MAPPED** and shows the channel and number.
4. To remove a mapping, select its control and press `Backspace` or `Delete`, or click **CLEAR**.
5. Click **MIDI LEARN** again when you are done.

Mapped controls keep working while Learn is on, so you can test each one. The new mapping replaces the control's old one, and SLKTR saves it at once.

| Learn state | What happens next |
| --- | --- |
| Off | Controllers work as mapped. |
| On, nothing selected | Mapped controls still work. Click an on-screen control to select it. |
| **WAITING** | The next knob, fader or button you use is mapped. Releasing a button does not count. |
| **MAPPED** | The learn bar shows the result and whether it was saved. Click another control to map it. |
| Timed out | The control is no longer waiting. Only a wait started with a time limit from the CLI or MCP can time out. The learn bar shows the seconds left. |

The learn bar also has:

| Button | What it does |
| --- | --- |
| Preset name | Loads the next preset and replaces the current mapping. |
| **PICKUP** | Turns soft takeover on or off. When it is on, a knob or fader does nothing until it reaches the on-screen value, so values do not jump. Off by default. |
| **LED** | Turns controller lights on or off. On by default. |
| **DEF** | Restores the built-in 8-Fader Console mapping. |
| **SAV** / **LOD** | Saves or loads your mapping file. |
| **EXP** / **IMP** | Exports or imports a mapping as a JSON file. |

### 14-bit pitch faders

A normal MIDI control has 128 steps. A 14-bit control has 16,384, which makes a pitch fader much smoother. SLKTR supports two kinds:

- **Paired CC:** CC `0` to `31` sends the coarse half and the CC 32 numbers higher sends the fine half. MIDI Learn detects the pair when the fine half arrives within 30 ms, and the learn bar shows `(14-bit)`.
- **Pitch bend:** always 14-bit.

SLKTR joins two CC numbers only when you map them as a 14-bit pair. Other controls on CC `32` to `63` work as normal.

If Learn does not detect the pair, set it yourself:

```powershell
slktr-cli midi learn bind param:deck_a_pitch --cc 0 --channel 1 --14bit
```

### Relative encoders

An endless encoder sends the direction and size of each turn, not a position. MIDI Learn maps a CC as a normal knob, so map an encoder with the CLI or MCP and name its format:

```powershell
slktr-cli midi learn bind param:echo_feedback --cc 20 --relative twos_complement
```

| Format | How it reports a turn |
| --- | --- |
| `twos_complement` | `1` to `63` is up, `127` down to `65` is down. |
| `binary_offset` | `64` is no movement, higher is up, lower is down. |
| `sign_magnitude` | `1` to `63` is up, `65` to `127` is down. |

Add `--sensitivity` to scale each step, or `--invert` to reverse the direction. Use a sensitivity between `0.05` and `8`: values outside that range are limited when SLKTR loads the mapping again.

### Controller lights (MIDI out)

SLKTR sends its state back to the controller, so button lights follow the app even when you use the mouse or keyboard. It sends only what changed. When a controller reconnects, it sends every light again.

Lights can follow play, cue, loop, FX sends, DVS mode, hot cues, key lock, sync, headphone cue, filter, recording and Mic state. The light rules come from the preset. MIDI Learn does not create them, so to add or change a light, edit the `leds` list in an exported JSON file and import it.

### Starter presets

| Preset | Layout |
| --- | --- |
| **8-Fader Console** | Eight-fader mixer such as the Akai MIDI Mix. This is the default. |
| **Reloop RP-8000 MK2** | Two turntables: Deck A on MIDI channel 1, Deck B on channel 2. 14-bit pitch, hot cues on pads 1–4, and INT, ABS, REL and THRU on pads 5–8. |
| **Generic 2-Deck Controller** | Deck A on channel 1, Deck B on channel 2 and the mixer on channel 7. |

> **The Reloop RP-8000 MK2 preset is provisional.** Its CC and Note numbers are a starting layout and have not been checked on the hardware. Test every control and light before you play out. Use MIDI Learn for any control that does not respond.

### Save and share presets

```powershell
slktr-cli midi preset list
slktr-cli midi preset load "Generic 2-Deck Controller"
slktr-cli midi preset save "My Club Setup"
```

Loading a preset replaces the current mapping, so save yours first. Add `--overwrite` to replace a saved preset. Names can have up to 64 letters, digits, spaces, `_` and `-`.

Mappings and presets are JSON files:

| Platform | Current mapping | Saved presets |
| --- | --- | --- |
| Windows | `%APPDATA%\SLKTR\mapping.json` | `%APPDATA%\SLKTR\midi\` |
| macOS | `~/Library/Application Support/SLKTR/mapping.json` | `~/Library/Application Support/SLKTR/midi/` |
| Linux | `$XDG_CONFIG_HOME/slktr/mapping.json` (or `~/.config/slktr/mapping.json`) | The `midi/` folder beside it |

SLKTR 0.2.0 writes **mapping schema 3**, which adds 14-bit controls, relative encoders, response curves, soft takeover and lights. Files from schema 1 and 2 still load. Older versions of SLKTR cannot read schema 3 files, so export a copy before you upgrade if you may go back.

### Mapping behavior

- A mapping stores the MIDI channel (`1` to `16`). A mapping without a channel responds to all of them.
- The center position of a hardware control (`CC 64`) maps to the exact center of pitch, crossfader and similar controls.
- `DeckFxHold` and `MicPtt` press on Note On or `CC >= 64`, and release on Note Off (`velocity 0`) or `CC < 64`.

### Learnable parameters (`ParamId::COUNT = 234`)

Version 0.2.0 adds no parameters. DVS modes are MIDI actions, such as `action:dvs_mode:a:rel`. These parameters were added in 0.1.9:

- **Mic Channel (`216–226`):** `mic_enabled`, `mic_gain`, `mic_hpf`, `mic_eq_low`, `mic_eq_high`, `mic_mute`, `mic_talkover_enabled`, `mic_talkover_depth`, `mic_talkover_threshold`, `mic_echo_send`, `mic_reverb_send`, plus momentary action `MicPtt`.
- **Sound System FX Rack (`227–233`):** `echo_ping_pong`, `echo_saturation`, `echo_to_reverb_send`, `reverb_pre_delay`, `fx_return_hpf`, `fx_return_level`, `fx_return_kill`.

## Sound Presets and recall scoping

Sound Presets are **FX-scoped** so you can switch dub setups mid-set without disturbing your mix:

- **What presets recall:** Tape Echo, Spring/Room Reverb, Sound System FX Rack return settings, Dub Filter, Dub Siren, Colour Filter, Bus Glue, per-deck/per-pad FX sends, and Mic Channel DSP/send settings (gain, HPF, 2-band EQ, mute, talkover settings, and Mic echo/reverb sends).
- **What presets leave untouched:** Deck tracks, transport, cues, loops, pitch/sync/key-lock, 4-band isolators, crossfader, master gain, limiter, headphone monitoring, and **`MIC_ENABLED`**.
- **Silent-Mic safety:** Because `MIC_ENABLED` is excluded from preset recall, an `OFF` Mic stays silent when you load a preset, and any held `PTT` is released.
- **Device persistence:** Your chosen Mic input device is saved in `settings.json`, independent of Sound Presets.

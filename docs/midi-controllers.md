---
title: MIDI Controllers
description: Connect a MIDI controller, load a ready-made setup, assign buttons and knobs, and share your mapping.
order: 8
---

# MIDI Controllers

## Connect your controller

1. Plug it in. SLKTR finds it within a few seconds.
2. Check the bottom line. It shows the name of your controller.
3. Move a fader to see if something moves on screen.

If it does nothing, load a preset or assign the controls yourself.

## Load a ready-made setup

1. Click **MIDI** in the top bar, or press `F6`. The MIDI Learn bar opens in one row at the bottom of the window, left of **REC**. The panels do not move.
2. Click the preset list in the bar and choose the one you want. The list shows the built-in presets and the ones you saved.
3. Click **EXIT**.

| Preset | For |
| --- | --- |
| **8-Fader Console** | Mixers with eight faders, such as the Akai MIDI Mix. This is the normal setup. |
| **Reloop RP-8000 MK2** | Two of these turntables. Set Deck A to MIDI channel 1 and Deck B to channel 2. |
| **Generic 2-Deck Controller** | Most controllers with two decks. If some controls do not match, assign them yourself. |

In the generic preset, the volume faders control **A VOL** and **B VOL**, and the sound band knobs are normal (0 dB) when they point straight up.

Choosing a preset replaces your current setup. Export yours first if you want to keep it.

## Assign a control

1. Click **MIDI**.
2. Click the control on screen, such as **PLAY** or **CUT**. The bar shows **WAITING**.
3. Move the knob or fader, or press the button on your controller. The bar shows **MAPPED**.
4. Repeat for other controls, then click **EXIT** or press `Esc`.

SLKTR saves each one at once, and your controller keeps working while you assign. A newly assigned sound band knob is normal (0 dB) when it points straight up (CC 64).

While the **MIDI** bar is open, click the control on screen and press `Backspace` to remove its assignment.

![The MIDI bar with five numbered controls](images/midi-learn.webp)

1. **Preset.** Click to open the list and choose a setup.
2. **PICKUP.** When this is on, a knob does nothing until it reaches the value on screen. Turn it on if values jump when you change presets or decks. A knob or fader that has not reached that value does not stop AutoDJ either. Each control picks up on its own, so two controls on one setting do not make it jump. A mode change, a new preset, a new assignment or a reconnected controller makes the controls it affects pick up again.
3. **LED.** Lets SLKTR switch the lights on your controller.
4. **CLEAR.** Removes the assignment from the control you selected.
5. **EXIT.** Closes the bar.

The buttons between **CLEAR** and **EXIT** manage your setup:

| Button | What it does |
| --- | --- |
| **DEF** | Goes back to the normal 8-fader setup. |
| **SAV** / **LOD** | Saves your setup, or loads the last one you saved. |
| **EXP** / **IMP** | Saves your setup as a file to share or keep, or opens one. |

## Setups from before 0.2.2

In 0.2.1, **GAIN** and the deck volume were one control. SLKTR now has two, so it updates older setups when it loads them:

- A fader or normal knob on a deck's **GAIN** now moves **A VOL** or **B VOL**. To use it for **GAIN** again, assign it again.
- An endless knob on **GAIN** stays on **GAIN**.
- The sound band knobs of the generic preset are now normal when they point straight up. Other setups keep their old positions.
- The **8-Fader Console** preset keeps its faders and their positions, with 0 dB at 72% of the travel. Its CC 2 now moves **B VOL**.

## If something does not work

| Problem | What to do |
| --- | --- |
| The controller does not appear | Close other DJ apps that use it. Open the menu and choose **RESCAN DEVICES**. |
| SLKTR uses the wrong device | [Choose the device](#choose-the-device) yourself. |
| Both decks react to one side | Set each side of your controller to its own MIDI channel, then assign both sides again. |
| An endless knob jumps | It needs a special setting. See [Endless knobs](#endless-knobs). |
| Values jump | Turn on **PICKUP**. |

## Go further

These tasks need the [command line](cli-and-mcp.md#midi-controllers-requires-slktr-open), with SLKTR open.

### Choose the device

SLKTR prefers MIDI Mix, Akai and Reloop controllers, then uses the first one it finds. To choose another:

```powershell
slktr-cli midi ports
slktr-cli midi set --input "My Controller" --output "My Controller"
```

Use `auto` in place of the name to let SLKTR choose again.

### Save more than one setup

```powershell
slktr-cli midi preset save "My Club Setup"
slktr-cli midi preset load "My Club Setup"
```

Add `--overwrite` to replace a saved setup. A name can have up to 64 letters, numbers, spaces, `_` and `-`.

### Smooth pitch faders

Some faders send 16,384 steps instead of 128. SLKTR notices this when you assign the fader, and the bar shows **(14-bit)**. If it does not, assign it like this:

```powershell
slktr-cli midi learn bind param:deck_a_pitch --cc 0 --channel 1 --14bit
```

Use the lower of the two CC numbers, from `0` to `31`. Pitch bend faders are always smooth.

### Endless knobs

An endless knob sends movement, not a position. Assign it with its format:

```powershell
slktr-cli midi learn bind param:echo_feedback --cc 20 --relative twos_complement
```

| Format | What the knob sends |
| --- | --- |
| `twos_complement` | `1` to `63` for up, `127` down to `65` for down |
| `binary_offset` | More than `64` for up, less than `64` for down |
| `sign_magnitude` | `1` to `63` for up, `65` to `127` for down |

Your controller's manual tells you which one it uses. Add `--sensitivity` (`0.01` to `10`) to change how fast it moves, or `--invert` to reverse it. When SLKTR loads the mapping again, the sensitivity is limited to `0.05` to `8`.

### Controller lights

Lights can follow play, cue, loop, effects, timecode mode, hot cues, key lock, sync, headphones, filter, recording and the microphone. The rules come from the preset. To change them, export your setup, edit the `leds` list in the file and import it again.

### How assignments work

- An assignment with a MIDI channel answers to that channel only. One without a channel answers to all of them.
- The middle of a knob (`64`) is the exact center of controls such as pitch and the crossfader.
- Buttons you hold, such as **HOLD** and **PTT**, turn on at `64` or more and off below `64`.
- SLKTR 0.2.0 and later save setups in a format that older versions cannot read. Export a copy before you upgrade if you may go back.

The files are in [your settings folder](settings-and-files.md#where-slktr-keeps-its-files): `mapping.json` for the current setup, and the `midi` folder for the ones you saved by name.

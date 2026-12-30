---
title: MIDI Controllers
description: Connect a MIDI controller, load a ready-made setup, assign buttons and knobs, and share your mapping.
order: 8
---

# MIDI Controllers

## Connect your controller

1. Plug it in. SLKTR finds it within a few seconds, also while it is running.
2. Check the bottom line. It shows the name of your controller.
3. Move a fader to see if something moves on screen.

If you unplug it, SLKTR waits and connects again when it returns. The lights come back too. SLKTR turns the lights off when you close it or choose another **Output**. If it does nothing, load a preset or assign the controls yourself.

## The MIDI page

Click **SETTINGS** (`≡`), then **MIDI**.

![The MIDI page with nine numbered controls](images/settings-midi.webp)

1. **MIDI Learn.** Closes Settings and opens the [MIDI Learn bar](#assign-a-control).
2. **Input.** The controller SLKTR listens to. **Automatic** prefers MIDI Mix, Akai and Reloop controllers, then uses the first one it finds.
3. **Output.** The device that gets the lights.
4. **LED.** Lets SLKTR switch the lights on your controller.
5. **Preset.** The built-in and saved setups.
6. **Default / Save / Load / Export / Import.** See [Manage your setup](#manage-your-setup).
7. **14-BIT.** New assignments use the finer 14-bit range when your controller sends it.
8. **PICKUP.** A knob does nothing until it reaches the value on screen.
9. **Encoder mode.** For endless knobs. See [Endless knobs](#endless-knobs).

The badge beside each device shows **CONNECTED**, **WAITING** or **OFF**. At the bottom, **CONTROLLER CHECK** shows the channel, control, value and target of the last thing you touched. Use it to test a controller.

**14-BIT** and **Encoder mode** apply to new assignments, and SLKTR remembers them.

## Load a ready-made setup

1. Open **MIDI** and choose a setup in the **Preset** list. You can also click **MIDI** in the top bar, or press `F6`, and use the list in the bar.
2. Test a few controls.

| Preset | For |
| --- | --- |
| **8-Fader Console** | Mixers with eight faders, such as the Akai MIDI Mix. This is the normal setup. |
| **Reloop RP-8000 MK2** | Two of these turntables. Set Deck A to MIDI channel 1 and Deck B to channel 2. |
| **Generic 2-Deck Controller** | Most controllers with two decks. If some controls do not match, assign them yourself. |

In the generic preset, the volume faders control **A VOL** and **B VOL**, and the sound band knobs are normal (0 dB) when they point straight up.

Choosing a preset replaces your current setup, and turns off the lights of the old one. Export yours first if you want to keep it.

## Assign a control

1. Click **MIDI** in the top bar, or press `F6`. A row opens at the bottom of the window.
2. Click the control on screen, such as **PLAY** or **CUT**. Controls you can assign have a flat, see-through teal tint. Four corner brackets mark the one you chose. The bar shows **WAITING**.
3. Move the knob or fader, or press the button on your controller. The bar shows **MAPPED**.
4. Repeat for other controls, then click **EXIT** or press `Esc`.

Turning on **MIDI** ends [KEY mode](keyboard-and-mouse.md#set-keys-on-the-console), which sets keyboard shortcuts. Opening Settings ends MIDI Learn. SLKTR saves each assignment at once, and your controller keeps working while you assign. A newly assigned sound band knob is normal (0 dB) when it points straight up (CC 64).

While the bar is open, click the control on screen and press `Backspace` to remove its assignment.

![The MIDI Learn bar with ten numbered controls](images/midi-learn.webp)

1. **Preset.** Click to open the list and choose a setup.
2. **PICKUP.** When this is on, a knob does nothing until it reaches the value on screen. Turn it on if values jump when you change presets or decks. A knob or fader that has not reached that value does not stop AutoDJ either. Each control picks up on its own, so two controls on one setting do not make it jump. A mode change, a new preset, a new assignment or a reconnected controller makes the controls it affects pick up again.
3. **LED.** Lets SLKTR switch the lights on your controller.
4. **CLEAR.** Removes the assignment from the control you selected.
5. **Default.** Goes back to the normal 8-fader setup.
6. **Save.** Keeps your setup.
7. **Load.** Brings back the last one you saved.
8. **Export.** Saves your setup as a file to share or keep.
9. **Import.** Opens a setup file.
10. **EXIT.** Closes the bar.

## Manage your setup

The same five buttons are in the bar and on the **MIDI** page.

When a setup that you saved by name is selected, **Save** also updates it, both in the bar and on the page. On the **MIDI** page, **Delete** removes it after you click **Confirm delete**. The loaded mapping stays.

## Setups from before 0.2.2

In 0.2.1, **GAIN** and the deck volume were one control. SLKTR now has two, so it updates older setups when it loads them:

- A fader or normal knob on a deck's **GAIN** now moves **A VOL** or **B VOL**. To use it for **GAIN** again, assign it again.
- An endless knob on **GAIN** stays on **GAIN**.
- The sound band knobs of the generic preset are now normal when they point straight up. Other setups keep their old positions.
- The **8-Fader Console** preset keeps its faders and their positions, with 0 dB at 72% of the travel. Its CC 2 now moves **B VOL**.

## If something does not work

| Problem | What to do |
| --- | --- |
| The controller does not appear | Close other DJ apps that use it. Unplug it and plug it in again. |
| SLKTR uses the wrong device | Choose it in **Input** and **Output** on the **MIDI** page. |
| Both decks react to one side | Set each side of your controller to its own MIDI channel, then assign both sides again. |
| An endless knob jumps | Choose its **Encoder mode** and assign it again. See [Endless knobs](#endless-knobs). |
| Values jump | Turn on **PICKUP**. |

## Endless knobs

An endless knob sends movement, not a position. Before you assign it, choose its **Encoder mode** on the **MIDI** page:

| Mode | What the knob sends |
| --- | --- |
| **Absolute** | A position. Use this for normal knobs and faders. |
| **Two's Complement** | `1` to `63` for up, `127` down to `65` for down |
| **Binary Offset** | More than `64` for up, less than `64` for down |
| **Sign-Magnitude** | `1` to `63` for up, `65` to `127` for down |

Your controller's manual tells you which one it uses. Set **Absolute** again afterwards.

## Go further

These tasks need the [command line](cli-and-mcp.md#midi-controllers-requires-slktr-open), with SLKTR open.

### Save more than one setup

```powershell
slktr-cli midi preset save "My Club Setup"
slktr-cli midi preset load "My Club Setup"
```

Add `--overwrite` to replace a saved setup. A name can have up to 64 letters, numbers, spaces, `_` and `-`. Saved setups appear in the **Preset** list.

### Smooth pitch faders

Some faders send 16,384 steps instead of 128. With **14-BIT** on, SLKTR notices this when you assign the fader, and the bar shows **(14-bit)**. If it does not, assign it like this:

```powershell
slktr-cli midi learn bind param:deck_a_pitch --cc 0 --channel 1 --14bit
```

Use the lower of the two CC numbers, from `0` to `31`. Pitch bend faders are always smooth.

### Knob sensitivity

To assign an endless knob from the command line:

```powershell
slktr-cli midi learn bind param:echo_feedback --cc 20 --relative twos_complement
```

The formats are `twos_complement`, `binary_offset` and `sign_magnitude`. Add `--sensitivity` (`0.01` to `10`) to change how fast it moves, or `--invert` to reverse it. When SLKTR loads the mapping again, the sensitivity is limited to `0.05` to `8`.

### Controller lights

Lights can follow play, cue, loop, effects, timecode mode, hot cues, key lock, sync, headphones, filter, recording and the microphone. The rules come from the preset. To change them, export your setup, edit the `leds` list in the file and import it again.

### How assignments work

- An assignment with a MIDI channel answers to that channel only. One without a channel answers to all of them.
- The middle of a knob (`64`) is the exact center of controls such as pitch and the crossfader.
- Buttons you hold, such as **HOLD** and **PTT**, turn on at `64` or more and off below `64`.
- SLKTR 0.2.0 and later save setups in a format that older versions cannot read. Export a copy before you upgrade if you may go back.

The files are in [your settings folder](settings-and-files.md#where-slktr-keeps-its-files): `mapping.json` for the current setup, and the `midi` folder for the ones you saved by name.

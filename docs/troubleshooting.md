---
title: Troubleshooting
description: Fix missing sound, crackles, tracks that will not load, sync problems and more.
order: 9
---

# Troubleshooting

Start with the bottom line of the window. SLKTR explains most problems there.

## No sound

Check these in order:

1. **Is the deck playing?** The waveform should move.
2. **Is the crossfader on the right side?** Double-click it to put it in the middle.
3. **Are the volumes up?** Look at **GAIN**, **MASTER** and the sound bands. Press `1` to `4` if a band is cut.
4. **Is the right output chosen?** Open the menu and look at **MAIN / MASTER OUT**.
5. **Is the level meter moving?** If it is, SLKTR works. Check your interface, amplifier and speakers.
6. **Still nothing?** Open **AUDIO I/O & CHANNEL MATRIX**, press **RESCAN DEVICES**, choose your device and press **APPLY**.

If SLKTR says your device does not support 44.1 or 48 kHz, set the device to 44100 Hz or 48000 Hz in your computer's sound settings, then press **RESCAN DEVICES** in the audio window. If SLKTR runs at the other rate, the sound still works and your choice is kept.

## SLKTR closes when it starts an ASIO driver

Open SLKTR again. It skips the driver and uses your computer's default output. It keeps doing this every time you open it, until you press **APPLY** in the audio window.

To stop using the driver, click **WASAPI** or choose another driver, then press **APPLY**. To try the same driver again, just press **APPLY**. See [If a driver closes SLKTR](audio-setup.md#if-a-driver-closes-slktr).

## No sound in the headphones

- Choose an output under **PHONES OUT** in the menu. **OFF / SPLIT** means there is no separate output.
- Press the headphone button of the deck you want to hear.
- Turn up **PHONES**, and turn **CUE MIX** to the left.

## Crackles or gaps

1. Choose a larger **BUFFER** in **AUDIO I/O & CHANNEL MATRIX**, such as `512`.
2. Close other programs, above all browsers and video apps.
3. On a laptop, plug in the charger and turn off battery saving.
4. Wait until **ANALYZE** finishes, or cancel it.
5. Plug your interface straight into the computer, not into a hub.

If the crackles come from one **LIVE** deck, turn its **BUF** knob up.

If the sound is harsh and **CLIP** lights up, it is too loud. Turn down **GAIN**.

## A track does not load

| What you see | What to do |
| --- | --- |
| **MISSING** | The file has moved. If the track came from **IMPORT**, click **RELINK**. If not, add its folder again. |
| The deck says it is already loading | Wait a moment and try again. |
| SLKTR asks before loading | The deck is playing. Confirm, or choose the other deck. |
| The track is too long | A track can be about 46 minutes. Split it into parts. |
| The file does not appear in the library | Check the type: WAV, MP3, FLAC, M4A, AAC, Ogg, Opus or AIFF. Protected files from streaming services do not work. |

## Sync, loops or beat jump do not work

- Press **ANALYZE**. SLKTR needs the tempo first.
- Choose **MASTER** on the deck to follow, and **SYNC** on the other one. Without a **MASTER**, SLKTR picks a playing deck for you, and it may be the wrong one.
- If the beats are off, [set the first beat](decks-and-mixing.md#if-the-beats-do-not-line-up).
- If the pitch fader and **SYNC** are dimmed, timecode controls the deck. Choose **INT** to use them.
- If a loop is too long for the rest of the track, choose a shorter one.

## AutoDJ stops or does not start

Look at the message at the bottom left. See [If AutoDJ waits](library-and-autodj.md#if-autodj-waits).

If it says **MANUAL TAKEOVER**, you moved a control. Click **AUTO** again.

## The library looks empty

- Clear the search box.
- Turn off **KEY MATCH** and **±6% BPM**.
- Click **ALL TRACKS**.

## The microphone does not work

1. Turn it on with the round button beside **MIC**.
2. Turn off **MUTE**.
3. Check the device and turn up **GAIN**.
4. On macOS, open **System Settings**, then **Privacy & Security**, then **Microphone**, and allow SLKTR.
5. On Windows, open **Settings**, then **Privacy & security**, then **Microphone**, and allow desktop apps.

If the music gets quieter by itself, **TALK** is on and the microphone hears it. Raise **THRESH** or turn **TALK** off.

## An effect keeps ringing

Press **FX KILL**, or turn down **FB** in **TAPE ECHO**. **STOP AUDIO** clears every effect at once.

## The keyboard does nothing

- You may be typing in a box. Press `Esc`.
- Another window may be in front. Click SLKTR.
- `5` to `8` work only with two decks on screen.

## SLKTR does not open

- **Windows says it protected your PC:** choose **More info**, then **Run anyway**. SLKTR is not signed yet.
- **macOS blocks it:** see [Install on macOS](getting-started.md#macos).
- **Linux shows an error:** install the packages in [Install on Linux](getting-started.md#linux).
- **It worked before:** rename [the settings folder](settings-and-files.md#where-slktr-keeps-its-files) and try again. If that helps, your files are still in the renamed folder.
- **The sample kits are missing:** keep the `Library` folder beside `slktr.exe`. Extract the whole ZIP file, and do not run SLKTR from inside it.

## Controllers and timecode

- [MIDI controllers](midi-controllers.md#if-something-does-not-work)
- [Timecode calibration](timecode-vinyl.md#if-calibration-does-not-work)
- [Unplugged devices](audio-setup.md#if-a-device-is-unplugged)

## Ask for help

[Open an issue on GitHub](https://github.com/Desik/SLKTR/issues) and tell us:

- your SLKTR version, shown beside the logo
- your computer and system, such as Windows 11
- your audio interface or controller
- what you did, what you expected and what happened
- the message in the bottom line

A screenshot helps. Remove anything private first.

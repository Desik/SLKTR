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
3. **Are the volumes up?** Look at **GAIN**, **A VOL** and **B VOL**, **MASTER** and the sound bands. A yellow **VOL**, or a yellow **A VOL** or **B VOL** on a **LIVE** deck, means its volume is down. Press `Tab` to see **A VOL** and **B VOL**, or switch the deck knob to **VOL**. Press `1` to `4` if a band is cut.
4. **Is the right output chosen?** Open the menu and look at **MAIN / MASTER OUT**.
5. **Is the level meter moving?** If it is, SLKTR works. Check your interface, amplifier and speakers.
6. **Still nothing?** Open **AUDIO I/O & CHANNEL MATRIX**, press **RESCAN DEVICES**, choose your device and press **APPLY**.

If SLKTR says your device does not support 44.1 or 48 kHz, set the device to 44100 Hz or 48000 Hz in your computer's sound settings, then press **RESCAN DEVICES** in the audio window. If that does not help, choose another output device.

## SLKTR uses the other sample rate

If your device refuses the rate you chose, SLKTR runs at the other rate: 44.1 kHz or 48 kHz. It keeps your choice and shows a note in the audio window. The sound still works.

To use your chosen rate, set the device to that rate in its own settings, such as in Voicemeeter. Then change **RATE** in the audio window, or restart SLKTR. A rate button that your device does not support is dimmed. **88.2 kHz** and **96 kHz** cannot be chosen.

## SLKTR closes when it starts an ASIO driver

Open SLKTR again. It skips that driver, uses **System Default** and says why. It keeps skipping the driver every time you open SLKTR, until you apply an output. To try the driver again, press **APPLY** in the audio window, also when you change nothing. Choosing an output in the main menu, or changing an audio setting from the command line (anything except the booth level alone), also tries it again.

To stop using the driver, click **WASAPI** or choose another driver, then press **APPLY**. If SLKTR closes again while it starts the driver, the driver stays skipped. See [If a driver closes SLKTR](audio-setup.md#if-a-driver-closes-slktr).

## An ASIO driver does not start

When you choose an ASIO driver, SLKTR checks it before **APPLY** becomes available. If the driver cannot be used, the window tells you why and asks you to choose another driver or switch back to **WASAPI**.

- If the window says the driver has no outputs or its hardware is not connected, connect the interface and turn it on. Then choose the driver again.
- If the driver does not start, make sure the interface is on and its own ASIO driver is installed. Close other programs that use the interface, then choose the driver again in the **OUTPUT** list. Press **RESCAN ASIO** if you just installed the driver. SLKTR does not install drivers.
- If it still does not work, choose another ASIO driver, or click **WASAPI** and press **APPLY**.

See [Use an ASIO driver](audio-setup.md#use-an-asio-driver-windows).

## The window looks different after the update

Some effects and colors look different after the update:

- **Effect panels.** Tape Echo now has a block of four buttons for **SYNC**, the beat, **TAP** and **PP**, with **CLK** in its header. Dub Siren has **FIRE** with **LATCH** below it, and its wave buttons are labeled **OSC** and **LFO**. Each effect now has one preset button in place of the arrows. An effect that is off is dimmed.
- **DUB FILTER** now starts on, but it is neutral: **CUT** is at `20 kHz`, so it does not change the sound until you turn **CUT**.
- **Colors.** Every knob shows its level with a colored ring, and waveforms look smoother. To change the waveforms, see [Change the waveform view](decks-and-mixing.md#change-the-waveform-view).
- **Skin name.** The **RASTA** skin is now called **REGGAE**. SLKTR keeps the skin you chose.
- **Names.** **PREPARE** is now **QUEUE**, and **STOP ALL** is now **STOP PADS**.

After the 0.2.2 update:

- **Mixer.** **GAIN** is now the trim, from -12 to +12 dB. **A VOL** and **B VOL** are the deck volumes, from silent to 0 dB. Choose **SYSTEM**, **CLUB** or **STANDARD** in the **ISOLATOR** row. See [Choose the isolator mode](decks-and-mixing.md#choose-the-isolator-mode).
- **Tracks wait for PLAY.** Only **PREV**, **NEXT** and AutoDJ start the next track.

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

To check for dropouts on Windows, run `slktr-cli audio status`. It counts them for ASIO and normal Windows devices. With **System Default** the count is a minimum, because very short gaps cannot be seen there.

If the sound is harsh and **CLIP** lights up, it is too loud. Turn down **GAIN**, **A VOL**, **B VOL** or **MASTER**.

## A track does not load

| What you see | What to do |
| --- | --- |
| **MISSING** | The file has moved. Click **RELINK** and choose the folder where your music is now. It looks for all missing tracks, from your folders and imported crates. |
| SLKTR asks before loading | The deck is playing, or a **LIVE** deck is on. Confirm, or choose the other deck. |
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

If it says **AUTO: MANUAL TAKEOVER**, you moved a control. Click **AUTO** again. With **PICKUP** on, a control that has not reached the value on screen does not stop AutoDJ.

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

## Open the manual

Open the menu (`☰`) and choose **HELP / MANUAL** in the **GENERAL** section. SLKTR opens `Manual.html` from its folder in your browser. If `Manual.html` is missing, it opens the online manual at slktr.app/docs.

## Ask for help

[Open an issue on GitHub](https://github.com/Desik/SLKTR/issues) and tell us:

- your SLKTR version, shown beside the logo
- your computer and system, such as Windows 11
- your audio interface or controller
- what you did, what you expected and what happened
- the message in the bottom line

A screenshot helps. Remove anything private first.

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
4. **Is the right output chosen?** Open Settings, choose **Audio Routing** and look at the main device.
5. **Is the level meter moving?** If it is, SLKTR works. Check your interface, amplifier and speakers.
6. **Still nothing?** In **Audio Routing**, press **Rescan Devices**, choose your device and press **APPLY**.

If SLKTR says your device does not support 44.1 or 48 kHz, set the device to 44100 Hz or 48000 Hz in your computer's sound settings, then press **Rescan Devices** in **Audio Routing**. If that does not help, choose another output device.

## SLKTR uses the other sample rate

If your device refuses the rate you chose, SLKTR runs at the other rate: 44.1 kHz or 48 kHz. It keeps your choice and shows a note in **Audio Routing**. The sound still works.

To use your chosen rate, set the device to that rate in its own settings, such as in Voicemeeter. Then change the rate in **Audio Routing**, or restart SLKTR. The list leaves out rates your device does not support, and **88.2** and **96 kHz**.

## SLKTR closes when it starts an ASIO driver

Open SLKTR again. It skips that driver, uses **System Default** and says why. It keeps skipping the driver every time you open SLKTR, until you apply an output. To try the driver again, press **APPLY** in **Audio Routing**. Changing an audio setting from the command line (anything except the booth level alone) also tries it again.

To stop using the driver, click **WASAPI** or choose another driver, then press **APPLY**. If SLKTR closes again while it starts the driver, the driver stays skipped. See [If a driver closes SLKTR](audio-setup.md#if-a-driver-closes-slktr).

## An ASIO driver does not start

When you choose an ASIO driver, SLKTR checks it before **APPLY** becomes available. If the driver cannot be used, the page tells you why and asks you to choose another driver or switch back to **WASAPI**.

- If the page says the driver has no outputs or its hardware is not connected, connect the interface and turn it on. Then choose the driver again.
- If the driver does not start, make sure the interface is on and its own ASIO driver is installed. Close other programs that use the interface, then choose the driver again in the device list. Press **RESCAN ASIO** if you just installed the driver. SLKTR does not install drivers.
- If it still does not work, choose another ASIO driver, or click **WASAPI** and press **APPLY**.

See [Use an ASIO driver](audio-setup.md#use-an-asio-driver-windows).

## The window looks different after the update

After the 0.2.5 update:

- **IMPORT** now opens **IMPORT AND EXPORT**. Choose a library, click **REVIEW**, then choose **MERGE** or **MIRROR**. Nothing changes before you click **IMPORT**. See [Bring your crates from another app](library-and-autodj.md#bring-your-crates-from-another-app).
- **Recordings have no time limit.** **SAVE** opens an export window. You can export WAV, FLAC or MP3, trim silence, set the highest level and save a tracklist. Turn on **Quick Save** in Settings > **Recording** to export at once with your last choices. See [Record your mix](mic-effects-and-sampler.md#record-your-mix).
- **Settings** has a new **Backup** page and a new **Library health** section on **Library**. See [Back up your settings and library](settings-and-files.md#back-up-your-settings-and-library) and [Check your library](library-and-autodj.md#check-your-library).
- **Spanish.** Choose **ES** in Settings > **Appearance** to use Spanish on every screen. The language changes at once. See [Change how it looks](settings-and-files.md#change-how-it-looks).

After the 0.2.4 update:

- **Limiter.** A **LIM** / **GR** bar beside **MASTER** shows limiting. The limiter ceiling is `-1.0 dBFS`.
- **Echo and microphone.** The echo panel has a **TAPE** / **CLEAN** switch in its right column. The microphone panel is wider, with **PITCH** and **VOICE**. The full sound presets and microphone presets have new names. See [Effects, Microphone and Sampler](mic-effects-and-sampler.md).

After the 0.2.3 update, `≡` at the top left opens [Settings](settings-and-files.md#open-settings) instead of the old menu. The menu's choices are there.

After the 0.2.2 update:

- **Mixer.** **GAIN** is now the trim, from -12 to +12 dB. **A VOL** and **B VOL** are the deck volumes, from silent to 0 dB. Choose **Sound System**, **Club** or **Standard** in [Decks & Mixer](decks-and-mixing.md#set-how-the-decks-and-mixer-feel). See [Choose the isolator mode](decks-and-mixing.md#choose-the-isolator-mode).
- **Tracks wait for PLAY.** Only **PREV**, **NEXT** and AutoDJ start the next track.

After the 0.2.1 update, some effects and colors look different:

- **Effect panels and presets.** Each effect has one preset button in place of the arrows. An effect that is off is dimmed. The panels have changed since 0.2.1; see [The Screen](the-screen.md#effects).
- **DUB FILTER** starts on, but it is neutral: **CUT** is at `20 kHz`, so it does not change the sound until you turn **CUT**.
- **Colors.** Every knob shows its level with a colored ring, and waveforms look smoother. To change the waveforms, see [Change the waveform view](decks-and-mixing.md#change-the-waveform-view).
- **Skin name.** The **RASTA** skin is now called **REGGAE**. SLKTR keeps the skin you chose.
- **Names.** **PREPARE** is now **QUEUE**, and **STOP ALL** is now **STOP PADS**.

## Go back to version 0.2.4

Version 0.2.5 changes your library to a new format. Version 0.2.4 cannot open it, and does not change it. Before the change, SLKTR saved your old library in a folder named `library.db.pre-v2`, in [the settings folder](settings-and-files.md#where-slktr-keeps-its-files).

1. Close SLKTR.
2. Move `library.db`, and `library.db-wal` and `library.db-shm` if you see them, to another folder. Keep them.
3. Copy `library.db` from `library.db.pre-v2` to the settings folder.
4. Open version 0.2.4.

Changes that you made in 0.2.5 are not in the old library.

## Settings does not close

**Audio Routing** has changes that you have not applied. Press **APPLY** to use them, or **REVERT** to undo them. Then close Settings.

## No sound in the headphones

- In **Audio Routing**, choose a device and pair under **Cue / Phones**, and press **APPLY**. **Off** means there is no separate output.
- Press the headphone button of the deck you want to hear.
- Turn up **PHONES**, and turn **CUE MIX** to the left.

## Crackles or gaps

1. Choose a larger buffer in **Audio Routing**, such as `512`.
2. Close other programs, above all browsers and video apps.
3. On a laptop, plug in the charger and turn off battery saving.
4. Wait until **ANALYZE** finishes, or cancel it.
5. Plug your interface straight into the computer, not into a hub.

If the crackles come from one **LIVE** deck, turn its **BUF** knob up.

To check for dropouts on Windows, run `slktr-cli audio status`. It counts them for ASIO and normal Windows devices. With **System Default** the count is a minimum, because very short gaps cannot be seen there.

If the sound is harsh and **CLIP** lights up, it is too loud. Turn down **GAIN**, **A VOL**, **B VOL** or **MASTER**.

## A recording stops by itself

The bottom line says why. Click **SAVE** to keep what SLKTR recorded, or **×** and **DELETE** to remove it.

- **The drive is almost full:** free some space on the drive or choose another **Save folder** in Settings > **Recording**. SLKTR stops with less than 100 MB free.
- **The drive is too slow:** the missing sound becomes silence, so the recording stays in time. SLKTR shows how much is missing. It stops if 30 seconds are missing in all, or after 20 gaps.
- **The drive was removed:** connect it again and click **SAVE**. Do not unplug a drive while SLKTR is writing to it.
- **The sample rate changed:** SLKTR stops the recording and keeps what it recorded. Change the sample rate only when you are not recording.

See [How long you can record](mic-effects-and-sampler.md#how-long-you-can-record).

## A recording waits after a crash

If SLKTR closes while recording, or the power goes off, SLKTR offers the audio that it saved the next time you start. The last seconds can be missing, and more if the drive was slow.

Click **SAVE** to export it, or **×** and **DELETE** to remove it. If several recordings wait, SLKTR offers the oldest first. You cannot start a new recording until every waiting recording is deleted, or exported with **Quick Save**. See [If you did not export](mic-effects-and-sampler.md#if-you-did-not-export).

## The MP3 encoder is not used

Open Settings > **Recording** and look beside **MP3 encoder**. It shows why SLKTR cannot use the program you chose.

- **Not found:** click **CHOOSE FILE** and choose LAME or FFmpeg yourself. SLKTR does not include or download these programs.
- **It is not the program, or cannot make MP3:** choose another file. An FFmpeg without an MP3 encoder does not work.
- **The program stops during an export:** SLKTR makes all MP3 files of that export with the built-in encoder. The export window says so before the export when it knows, and again at the end.

After you choose a file, SLKTR keeps using it until you choose another one. There is no button to go back to the automatic search. See [Use your own MP3 encoder](mic-effects-and-sampler.md#use-your-own-mp3-encoder).

## An import or export is not available

- **SLKTR cannot read this version:** the source comes from a newer program than this SLKTR knows. Click **CHOOSE FILE...** or **CHOOSE FOLDER...** to try another source.
- **MIRROR is not available:** SLKTR could not read the whole source, the source is empty, or it is **NOT FOUND** or **NOT CHECKED**. Choose **MERGE**, or connect the drive or check the source again.
- **The numbers changed:** click **REVIEW** again. The library changed after the first review, so SLKTR needs a new preview before it writes anything.
- **A damaged backup cannot be restored:** choose another backup. Your current library stays as it is.
- **Engine DJ is left out on a USB drive:** the drive has an Engine Library that SLKTR did not create, or SLKTR could not verify it. SLKTR leaves the existing library alone.

## A USB copy stops

Read the bottom line. If the drive was removed or the copy was cancelled, connect the same drive and click **GO ON**. If the drive is full, free some space and click **GO ON**. SLKTR keeps what it already copied.

If another program changed a list or a copy on the drive, SLKTR keeps it unless you choose **REPLACE**. Copies of replaced lists are saved on your computer first. See [Copy crates to a USB drive](library-and-autodj.md#copy-crates-to-a-usb-drive).

## A track does not load

| What you see | What to do |
| --- | --- |
| **MISSING** | The file has moved. Click **RELINK** and choose the folder where your music is now. It looks for all missing tracks, from your folders and imported crates. To review the matches first, open Settings > **Library** and click **SMART RELINK**. |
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

Press **FX KILL**, turn down **FB** in **TAPE ECHO**, or turn **TAPE ECHO** off to drain the loop. **STOP AUDIO** clears every effect at once.

## The keyboard does nothing

- You may be typing in a box. Press `Esc`.
- Settings or a menu may be open. Press `Esc`.
- Another window may be in front. Click SLKTR.
- `5` to `8` work only with two decks on screen.
- A key may have been changed or removed. Check **Keybinds** in Settings.

## SLKTR does not open

- **Windows says it protected your PC:** choose **More info**, then **Run anyway**. SLKTR is not signed yet.
- **macOS blocks it:** see [Install on macOS](getting-started.md#macos).
- **Linux shows an error:** install the packages in [Install on Linux](getting-started.md#linux).
- **It worked before:** rename [the settings folder](settings-and-files.md#where-slktr-keeps-its-files) and try again. If that helps, your files are still in the renamed folder.
- **The sample kits are missing:** keep the `Library` folder beside `slktr.exe`. Extract the whole ZIP file, and do not run SLKTR from inside it.

## Still not working

Open Settings and choose **Diagnostics**. It shows the device, delay, dropouts, MIDI and a log of recent problems. **Copy Diagnostic Details** or **Export Log File** saves the values and the recent log for a bug report. See [Check for problems](settings-and-files.md#check-for-problems).

## A LIVE deck is silent

If its input was unplugged, the deck waits on **LIVE**. Plug the input in again, or click **FILE**. Also check **ON / OFF**, **MUTE** and the input pair in **Audio Routing**.

## Controllers and timecode

- [MIDI controllers](midi-controllers.md#if-something-does-not-work)
- [Timecode calibration](timecode-vinyl.md#if-calibration-does-not-work)
- [Unplugged devices](audio-setup.md#if-a-device-is-unplugged)

## Open the manual

Open Settings, choose **About** and click **Manual ↗**. SLKTR opens `Manual.html` from its folder in your browser. If `Manual.html` is missing, it opens the online manual at slktr.app/docs.

## Ask for help

[Open an issue on GitHub](https://github.com/Desik/SLKTR/issues) and tell us:

- your SLKTR version, shown beside the logo
- your computer and system, such as Windows 11
- your audio interface or controller
- what you did, what you expected and what happened
- the message in the bottom line

A screenshot helps. Remove anything private first.

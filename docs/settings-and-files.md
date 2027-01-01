---
title: Settings, Updates and Files
description: Use the Settings window, change the look and layout, check for problems, move your setup to another computer and back up your library.
order: 11
---

# Settings, Updates and Files

## Open Settings

Click **SETTINGS** (`≡`) at the top left, or press `Ctrl` + `,`. On a Mac, use `Cmd` instead of `Ctrl`.

![The Settings window with five numbered parts](images/settings-window.webp)

1. **SETTINGS.** Drag this heading, or the heading of the page, to move the window.
2. **Find a setting.** Type a word, such as `booth` or `skin`, to find the right page.
3. **Sections.** Click one to open its page.
4. **Page heading.** The name of the open page.
5. **×.** Closes the window. You can also press `Esc`.

Your music keeps playing while Settings is open. Keyboard shortcuts for the decks and the mouse wheel on the console do not work until you close it. Opening Settings ends [KEY mode](keyboard-and-mouse.md#set-keys-on-the-console) and MIDI Learn.

If **Audio Routing** has changes that you have not applied, Settings does not close. Press **APPLY** or **REVERT** first. On the **MIDI** page, `Esc` closes an open list first.

| Section | What it holds |
| --- | --- |
| **Audio Routing** | Speakers, headphones, booth and inputs. See [Audio Setup](audio-setup.md). |
| **Recording** | Status, Multitrack, Add to tracklist after, Quick Save, the save folder, the MP3 encoder and the tracklist. See [Record your mix](mic-effects-and-sampler.md#record-your-mix). |
| **Decks & Mixer** | Isolators, pitch range, crossfader and vinyl ramps. See [Set how the decks and mixer feel](decks-and-mixing.md#set-how-the-decks-and-mixer-feel). |
| **DVS** | Timecode vinyl. See [Timecode Vinyl](timecode-vinyl.md). |
| **MIDI** | Controllers. See [MIDI Controllers](midi-controllers.md). |
| **Keybinds** | Your own keyboard shortcuts. See [Change a shortcut](keyboard-and-mouse.md#change-a-shortcut). |
| **Appearance** | Skin, waveforms, tooltips, language and key names. |
| **Layout** | Which panels show, and in what order. |
| **Library** | Music folders, analysis, library health, import and export, and cleanup. |
| **Backup** | Save, find and restore copies of your library and settings, and choose how many automatic ones to keep. |
| **Performance** | How often the screen redraws. See [Set how often the screen redraws](#set-how-often-the-screen-redraws). |
| **Diagnostics** | Live status, log, equipment tests and your settings file. |
| **About** | Version, manual and updates. |

## Change how it looks

Open Settings and choose **Appearance**.

![The Appearance page with seven numbered parts](images/settings-appearance.webp)

1. **Preview.** Shows your choices on a sample waveform. Choose **Deck A** or **Deck B** to see each color.
2. **SKIN.** Choose **Matte**, **Reggae**, **Preamp** or **Roots**.
3. **Custom.** Your own skin. See [Make your own skin](#make-your-own-skin).
4. **Open skins folder.** Opens the folder for your skin files.
5. **3-Band / Mono.** Three colors for low, mid and high sounds, or one deck color.
6. **Smooth / Bars.** A smooth outline, or bars.
7. **Waveform colors.** **RGB**, **3-Band**, **Dub**, **Cool** or **Infrared**. Choosing one also turns on **3-Band**.

Under **INTERFACE**:

- **TOOLTIPS:** **DETAILED** shows the name, an explanation and the shortcut. **SIMPLE** leaves out the explanation. **OFF** shows nothing.
- **EN** or **ES:** English or Spanish. The whole app changes at once, also its messages, errors and Assisted Tests. Screen readers also read the controls in Spanish. Common booth labels such as Cue, Loop, BPM and Sync keep their usual names. Logs, the diagnostic report, the command line and the AI assistant tools stay in English. If your settings file names a language that this version does not know, SLKTR shows English and keeps your other settings.
- **Key notation:** how the library and decks show musical keys. **Standard** shows names such as Am, **Camelot** shows numbers such as 8A, and **Open Key** shows numbers such as 1m.

**Reset appearance** puts back the normal skin, waveforms, tooltips, language and key names.

You can also pick a skin from the colored squares in the top bar, or press `/` for the next one. Press `F11` for full screen. Drag the edge of the crate list or the queue to change its width, and double-click the edge to reset it.

Version 0.2.1 renamed the **RASTA** skin to **REGGAE**. If you used it, SLKTR keeps it after the update.

### Make your own skin

A skin is a small `.json` text file with your colors.

1. In **Appearance**, click **Open skins folder**.
2. Save your file there, for example `night-shift.json`.
3. Click the **Custom** card to use it. With more than one file, **Next custom skin** moves to the next one.

A skin file looks like this. Every color is `#` and six characters.

```json
{
  "schema_version": 1,
  "id": "night-shift",
  "name": "Night Shift",
  "colors": {
    "bg": "#121316", "panel": "#0C0D10", "panel_hi": "#181A20",
    "control_hover": "#20232B", "control_hover_line": "#3A3F4A",
    "well": "#060608", "line": "#2A2D35",
    "ink": "#E8EAEE", "muted": "#AEB4BF", "dim": "#7E8592",
    "green": "#3FE0B0", "red": "#FF4F47", "amber": "#FFC24D",
    "violet": "#B08CFF", "blue": "#5CC8FF", "learn": "#40E8FF",
    "deck_a": "#3FE0B0", "deck_b": "#63B7FF",
    "slot_accents": ["#FF4F47", "#FFC24D", "#B08CFF", "#5CC8FF"],
    "band_colors": ["#FF5C5C", "#FFD84D", "#59F28B", "#4FB3FF"]
  }
}
```

Use your own `id`, made of letters, numbers, `-` and `_`. If the file has a mistake, SLKTR does not offer it, and names it in **Diagnostics**. If the skin you use stops loading, SLKTR shows **Matte** and writes the reason in **Diagnostics**.

## Choose the layout

The two decks and the mixer always stay at the top, with the crossfader below the mixer. You can change what is below them. Open Settings and choose **Layout**.

![The Layout page with three numbered parts](images/settings-layout.webp)

1. **Mirrored Decks.** Turns Deck B's controls around, so the two decks match each other. The waveforms still move from left to right on both.
2. **FULL-WIDTH ROWS.** Move **Library**, **FX Rack** and **Sampler** up or down with the arrows. **HIDE** and **SHOW** switch them off and on. With **Library** hidden, large isolator faders take its place.
3. **UNIT SLOTS (FX RACK & MIC).** Change the order of **Tape Echo**, **Reverb**, **Dub Filter**, **Aux Punch**, **Dub Siren** and **Mic**. **Mic** also has **SHOW** and **HIDE**. On a wide window, the mic sits in the effects row. On a narrower one, it sits above it.

**Reset to Default** puts everything back.

The **LIBRARY**, **CONSOLE**, **SAMPLER** and **MIC** buttons in the top bar also show and hide these panels.

## Set how often the screen redraws

Open Settings and choose **Performance**. Change these only if the screen is slow or your computer runs hot. SLKTR remembers them. They change the screen only. Your controller, timecode records and AutoDJ respond as fast as before.

![The Performance page with three numbered controls](images/settings-performance.webp)

1. **Waveform Refresh Cap.** How often the waveforms may redraw: **30 fps**, **60 fps** (normal) or **Display rate**. A lower number uses less computer power.
2. **Reduce rendering when minimized.** Redraws much less often while the window is minimized. Normal is on.
3. **Pause hidden previews.** Stops the turntable markers on the decks while Settings covers them. Normal is on.

Below them, **LIVE RENDER BUDGET** shows the **Frame time**, the **Effective FPS** and the **Target budget**. They measure the time between screen updates while Settings is open. With **30 fps** or **60 fps**, the bar turns amber when updates are too slow.

## Sound presets

A sound preset stores your effects and microphone settings, so you can switch between setups during a set. Click **PRESET** in the top bar, or press `F7`.

SLKTR has seven: **Default** and six for different kinds of set.

| Preset | What it sets up |
| --- | --- |
| **Default** | The normal effects and microphone. |
| **Open Format** | Clean beat-timed echo, a short room, a rising siren and a clear voice. |
| **House / Techno** | Clean beat-timed echo that feeds a longer room, more glue and a slow rising siren. |
| **Hip-Hop / Scratch** | Clean echo on the beat, a short spring, a falling siren and a nearly dry voice. |
| **Latin / Sonidero** | A long tape echo and a big room, a voice 3 semitones lower, and effects on the pads. |
| **Bass / EDM** | Clean fast echo, a low cut on the effects, a driven filter and a falling bass siren. |
| **Reggae / Dub** | A dark tape echo, spring reverb, a dub siren, echo on the voice and effects on the pads. |

| Choice | What it does |
| --- | --- |
| **New** | Starts from the default sound and saves it as a file. Your **User** sound does not change. |
| **Save** | Keeps the current sound as **User**. If you saved one before, SLKTR asks before replacing it. |
| **Load** | Brings back **User**. |
| **Export** / **Import** | Saves the sound as a file to share or keep, or opens one. Your **User** sound does not change. |
| **Reset** | Goes back to **Default**. |

A preset changes the echo, reverb, filters, siren, glue, and the effect amounts for decks and pads. It also changes the microphone's sound, including **PITCH** and **VOICE**, but never turns the microphone on.

It does not touch your tracks, cues, loops, pitch, **GAIN**, **A VOL**, **B VOL**, sound bands, crossfader, master volume or headphones.

## Favorite effect presets

**TAPE ECHO**, **REVERB**, **DUB FILTER** and **DUB SIREN** each have their own presets. To keep one, open the effect's preset list and click the star beside it. The preset gets a number, and a numbered button appears beside the effect's name. Click a numbered button to recall that preset at any time.

- **TAPE ECHO:** up to 3 favorite buttons.
- **MIC:** up to 2 favorite buttons, shown in the wide microphone panel.
- **REVERB**, **DUB FILTER** and **DUB SIREN:** up to 4 favorite buttons each.
- With no favorites, there are no numbered buttons.

SLKTR keeps favorites by name. If an update removes or renames a preset, its favorite button is gone. Star a new one.

Click the number beside a preset in the list to remove it from your favorites. Favorites are saved in `settings.json` and stay when you restart SLKTR. For more about effect presets, see [Effects, Microphone and Sampler](mic-effects-and-sampler.md).

## Check for problems

Open Settings and choose **Diagnostics**. It has two pages: **Overview** and **Assisted Test**.

![The Diagnostics page with seven numbered parts](images/settings-diagnostics.webp)

1. **Overview.** Shows the audio engine, device, sample rate, buffer, delay, dropouts, MIDI, DVS, skin and version, and below them the recent log.
2. **Assisted Test.** Runs the [equipment tests](equipment-tests.md) inside SLKTR and shows your results.
3. **Rescan Devices.** Looks again for audio devices.
4. **Copy Diagnostic Details.** Copies the values and the recent log as plain text. Your home folder is shortened to `~`. Read it before you share it, because it names your devices.
5. **Export Log File.** Saves the same text to a file.
6. **Export Settings.** See [Move your setup to another computer](#move-your-setup-to-another-computer).
7. **Import Settings.** Brings a saved file back.

**Clear** empties the recent log.

If an equipment test left one of your settings changed, **Assisted Test** lists it. Click **Restore** to put back the setting from before the test, or **Keep mine** to keep it as it is now.

## Move your setup to another computer

**Export Settings** saves your settings, keyboard shortcuts, sound preset, MIDI mapping and presets, and skins in one file, `slktr-settings.json`. It does not contain your library, music, recordings or test results.

1. In **Diagnostics**, click **Export Settings** and choose where to save the file.
2. On the other computer, click **Import Settings** and choose the file.

SLKTR checks the whole file first. It then copies your current files to `backups/pre-import-<date and time>` in [the settings folder](#where-slktr-keeps-its-files), and uses most of the new ones at once. MIDI presets and skins that are not in the file stay.

The audio setup can wait for you. If the file uses other devices or channels, SLKTR opens **Audio Routing** with them filled in. Click **APPLY** to use them, or **REVERT** to keep your own. Device names differ between computers, so check them first.

A deck that is playing keeps its input and DVS settings. Stop it and import again. The sound can stop for a moment, so do not import during a set.

## The manual

Open Settings, choose **About** and click **Manual ↗**. It opens `Manual.html` in your browser, so the manual works without the internet. If the file is missing, it opens the online manual at [slktr.app/docs](https://slktr.app/docs/).

## Updates

SLKTR looks for a new version once a day. When there is one, a small label appears in the top bar. Click it to open the download page.

- To check now, open Settings, choose **About** and click **Check for Updates**.
- To stop the daily check, turn off **AUTOMATIC UPDATE CHECKS** on the same page. This also works without the internet.

SLKTR never downloads or installs anything by itself.

### Install a new version

1. Close SLKTR.
2. Download the new version and extract it.
3. Replace the old folder with the new one. On a Mac, replace `SLKTR.app`.

Your library and settings are in another folder, so they stay. If you put your own files in the SLKTR folder, move them out first.

If you come from version 0.1.7 or earlier, add your music folders again. The library format changed.

## Where SLKTR keeps its files

| System | Folder |
| --- | --- |
| Windows | `%APPDATA%\SLKTR` |
| macOS | `~/Library/Application Support/SLKTR` |
| Linux | `~/.config/slktr` |

On Windows, paste the folder name into the address bar of File Explorer.

| File | What it holds |
| --- | --- |
| `library.db` | Your crates, tags, cues, beat grids, play history and analysis |
| `settings.json` | Your settings, sound devices, skin, layout, keyboard shortcuts, waveform choices and favorite effect presets |
| `preset.json` | Your saved sound preset |
| `mapping.json` and `midi` | Your controller setups |
| `skins` | Your own skins |
| `recordings` | The records of waiting recordings, and unsaved recordings when you did not choose a Save folder |
| `backups` | Safety copies, including [automatic library backups](#back-up-your-settings-and-library) and those made before a settings import, and [copies of replaced Serato crates](library-and-autodj.md#bring-back-a-replaced-serato-crate) |
| `update_check.json` | The result of the last update check |
| `equipment-tests` | Test results, an unfinished test, settings to put back, and the last five safety copies |
| `asio_starting.lock` | Present while SLKTR starts your saved ASIO driver (Windows) |
| `asio_skipped.lock` | Present while SLKTR skips a saved ASIO driver (Windows) |

On Windows, you may also see the two ASIO lock files. If SLKTR closes while a saved ASIO driver starts, it skips that driver at each launch and uses **System Default**. A message tells you why. To try the driver again, open **Audio Routing** and click **APPLY**. See [Audio Setup](audio-setup.md#if-a-driver-closes-slktr).

## Back up your settings and library

1. Open Settings and choose **Backup**.
2. Under **CREATE A BACKUP**, choose **ZIP ARCHIVE** or **FOLDER**.
3. Click **CREATE BACKUP...** and choose where to save the copy.

The backup contains your library, including crates, cues and analysis. It also includes your saved app settings and custom keybinds when available. Back up your music and recordings separately.

SLKTR also makes a backup by itself before it changes many tracks at once, such as when you add a folder, import crates, merge duplicates, relink tracks or reset the library. These are folders named `SLKTR-auto-backup-<date and time>` inside `backups` in [the settings folder](#where-slktr-keeps-its-files).

SLKTR keeps the newest 10. To change this, click **2**, **5**, **10**, **25** or **ALL** beside **Number to keep** on the same page. A lower number takes effect after the next automatic backup. SLKTR never deletes backups you made yourself, or copies of Serato crates.

### Restore a backup

**RECENT BACKUPS** lists your five newest backups. Each one shows when and where it was saved, whether SLKTR or you made it, its format and its size.

1. Click **RESTORE** beside the backup you want. For any other backup, click **ZIP...** or **FOLDER...** beside **Restore another** and choose it.
2. SLKTR checks the whole backup. A damaged backup cannot be restored, and your library stays as it is.
3. In **REVIEW BACKUP RESTORE**, check the track and folder counts and whether the backup includes settings. Click **RESTORE BACKUP** to replace your current library. If the backup includes app settings and custom keybinds, SLKTR replaces those too.

SLKTR remembers the folders where you saved backups. A backup on a drive that is not connected leaves the list. Connect the drive and open the page again to see it. A backup that you moved or renamed may not be listed, but you can still choose it with **ZIP...** or **FOLDER...**.

### Copy the whole settings folder

To include files such as your saved sound preset, controller presets and custom skins, copy the whole settings folder.

1. Close SLKTR.
2. Copy the whole folder to another drive.

To restore it, close SLKTR and copy the folder back.

## Start again

- To empty the library, follow [Start again with an empty library](library-and-autodj.md#start-again-with-an-empty-library).
- **Reset everything:** close SLKTR and rename its folder. SLKTR makes a new one the next time you open it.

## Remove SLKTR

Delete the SLKTR folder or `SLKTR.app`. To remove your library and settings too, delete the folder above. Your music files stay where they are.

## Use SLKTR without the internet

SLKTR plays, mixes and records without a connection. It only goes online to look for a new version and, if `Manual.html` is missing, to open the online manual. These requests contain nothing about your music.

The manual works without the internet too: **Manual ↗** in Settings opens `Manual.html` from the folder you downloaded.

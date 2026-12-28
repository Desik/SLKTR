---
title: Settings, Updates and Files
description: Change the look and language, save sound presets, update SLKTR and back up your library.
order: 11
---

# Settings, Updates and Files

## Change how it looks

- **Skins:** click the colored squares in the top bar and choose **MATTE**, **REGGAE**, **PREAMP** or **ROOTS**. Press `/` for the next one. SLKTR remembers your skin.
- **Waveforms:** open the menu (`☰`) and look in the **GENERAL** section. The **WAVEFORM** row switches between **MONO** (one color) and **3-BAND** (low, mid and high colors), and between **CONT** (a smooth outline) and **BARS**. The **WAVE COLORS** row chooses the colors for **3-BAND**: **RGB**, **RBX**, **DUB**, **COOL** or **IR**.
- **Full screen:** press `F11`.
- **Panels:** click **LIBRARY**, **CONSOLE**, **MIC** and **SAMPLER** to show or hide them.
- **Width:** drag the edge of the crate list or the queue. Double-click the edge to reset it.

Your skin and your waveform choices are saved in `settings.json`.

Version 0.2.1 renamed the **RASTA** skin to **REGGAE**. If you used it, SLKTR keeps it after the update.

## Tooltips and language

Open the menu (`☰`).

- **TOOLTIPS:** **DETAILED** shows the name, an explanation and the shortcut. **SIMPLE** leaves out the explanation. **OFF** shows nothing.
- **KEYS:** how the library and decks show musical keys. **STANDARD** shows names such as Am, **CAMELOT** shows numbers such as 8A, and **OPEN KEY** shows numbers such as 1m.
- **LANGUAGE:** **EN** for English or **ES** for Spanish. This changes the tooltips only. The buttons stay in English.

## Sound presets

A sound preset stores your effects and microphone settings, so you can switch between setups during a set. Click **PRESET** in the top bar, or press `F7`.

SLKTR has five: **Default**, **Heavy Dub**, **Siren / FX Ready**, **Sound System** and **Steppers / Club**.

| Choice | What it does |
| --- | --- |
| **New** | Starts from the default sound and saves it as a file. Your **User** sound does not change. |
| **Save** | Keeps the current sound as **User**. If you saved one before, SLKTR asks before replacing it. |
| **Load** | Brings back **User**. |
| **Export** / **Import** | Saves the sound as a file to share or keep, or opens one. Your **User** sound does not change. |
| **Reset** | Goes back to **Default**. |

A preset changes the echo, reverb, filters, siren, glue, and the effect amounts for decks and pads. It also changes the microphone's sound, but never turns the microphone on.

It does not touch your tracks, cues, loops, pitch, **GAIN**, **A VOL**, **B VOL**, sound bands, crossfader, master volume or headphones.

## Favorite effect presets

**TAPE ECHO**, **REVERB**, **DUB FILTER** and **DUB SIREN** each have their own presets. To keep one, open the effect's preset list and click the star beside it. The preset gets a number, and a numbered button appears beside the effect's name. Click a numbered button to recall that preset at any time.

- **TAPE ECHO:** up to 3 favorite buttons.
- **REVERB**, **DUB FILTER** and **DUB SIREN:** up to 4 favorite buttons each.
- With no favorites, there are no numbered buttons.

Click the number beside a preset in the list to remove it from your favorites. Favorites are saved in `settings.json` and stay when you restart SLKTR. For more about effect presets, see [Effects, Microphone and Sampler](mic-effects-and-sampler.md).

## The manual

Open the menu (`☰`) and choose **HELP / MANUAL** in the **GENERAL** section. It opens `Manual.html` in your browser, so the manual works without the internet. If the file is missing, it opens the online manual at [slktr.app/docs](https://slktr.app/docs/).

## Updates

SLKTR looks for a new version once a day. When there is one, a small label appears in the top bar. Click it to open the download page.

- To check now, open the menu and choose **CHECK NOW**.
- To stop the daily check, turn off **CHECK FOR UPDATES**.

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
| `library.db` | Your crates, tags, cues, beat grids and analysis |
| `settings.json` | Your settings, sound devices, skin, waveform choices and favorite effect presets |
| `preset.json` | Your saved sound preset |
| `mapping.json` and `midi` | Your controller setups |
| `update_check.json` | The result of the last update check |
| `equipment-tests` | Test results, an unfinished test, settings to put back, and the last five safety copies |
| `asio_starting.lock` | Present while SLKTR starts your saved ASIO driver (Windows) |
| `asio_skipped.lock` | Present while SLKTR skips a saved ASIO driver (Windows) |

On Windows, you may also see the two ASIO lock files. If SLKTR closes while a saved ASIO driver starts, it skips that driver at each launch and uses **System Default**. A message tells you why. To try the driver again, open **AUDIO I/O & CHANNEL MATRIX** and click **APPLY**, or choose an output in the menu. See [Audio Setup](audio-setup.md#if-a-driver-closes-slktr).

## Back up your settings and library

1. Close SLKTR.
2. Copy the whole folder to another drive.

To restore it, close SLKTR and copy the folder back. This is not a copy of your music. Back up your music files too.

## Start again

- **Empty the library only:** open the menu and choose **RESET LIBRARY**.
- **Reset everything:** close SLKTR and rename its folder. SLKTR makes a new one the next time you open it.

## Remove SLKTR

Delete the SLKTR folder or `SLKTR.app`. To remove your library and settings too, delete the folder above. Your music files stay where they are.

## Use SLKTR without the internet

SLKTR plays, mixes and records without a connection. It only goes online to look for a new version and, if `Manual.html` is missing, to open the online manual. These requests contain nothing about your music.

The manual works without the internet too: **HELP / MANUAL** in the menu opens `Manual.html` from the folder you downloaded.

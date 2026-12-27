---
title: Settings, Updates and Files
description: Change the look and language, save sound presets, update SLKTR and back up your library.
order: 11
---

# Settings, Updates and Files

## Change how it looks

- **Skins:** click the colored squares in the top bar and choose **MATTE**, **RASTA**, **PREAMP** or **ROOTS**. Press `/` for the next one.
- **Full screen:** press `F11`.
- **Panels:** click **LIBRARY**, **CONSOLE**, **MIC** and **SAMPLER** to show or hide them.
- **Width:** drag the edge of the crate list or the queue. Double-click the edge to reset it.

## Tooltips and language

Open the menu (`☰`).

- **TOOLTIPS:** **DETAILED** shows the name, an explanation and the shortcut. **SIMPLE** leaves out the explanation. **OFF** shows nothing.
- **LANGUAGE:** **EN** for English or **ES** for Spanish. This changes the tooltips only. The buttons stay in English.

## Sound presets

A sound preset stores your effects and microphone settings, so you can switch between setups during a set. Click **PRESET** in the top bar, or press `F7`.

SLKTR has five: **Default**, **Heavy Dub**, **Siren / FX Ready**, **Sound System** and **Steppers / Club**.

| Choice | What it does |
| --- | --- |
| **New** | Starts from the default sound and saves it as a file. |
| **Save** | Keeps the current sound as **User**. This replaces the last one. |
| **Load** | Brings back **User**. |
| **Export** / **Import** | Saves the sound as a file to share or keep, or opens one. |
| **Reset** | Goes back to **Default**. |

A preset changes the echo, reverb, filters, siren, glue, and the effect amounts for decks and pads. It also changes the microphone's sound, but never turns the microphone on.

It does not touch your tracks, cues, loops, pitch, sound bands, crossfader, master volume or headphones.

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
| `settings.json` | Your settings and sound devices |
| `preset.json` | Your saved sound preset |
| `mapping.json` and `midi` | Your controller setups |
| `update_check.json` | The result of the last update check |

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

SLKTR plays, mixes and records without a connection. It only goes online to look for a new version, and that request contains nothing about your music.

From version 0.2.1, the manual works without the internet too. Open `Manual.html` in the folder you downloaded.

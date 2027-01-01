---
title: Translate SLKTR
description: Change the text of the app, or add a language, in two plain text files.
order: 15
---

# Translate SLKTR

This chapter is for people who want to correct a word or add a language. You do not need it to use SLKTR.

All the text on the screen is in the `locales` folder of the source code:

| File | Language |
| --- | --- |
| `locales/en.json` | English. It decides which texts exist. |
| `locales/es.json` | Spanish. |

The files become part of the program when it is built. SLKTR does not read them while it runs. If your settings file names a language that this version does not know, SLKTR shows English and keeps your other settings.

## Change a text

1. Open the file of your language.
2. Search for the words that you see on the screen.
3. Change the text on the right side. Do not change the name on the left.
4. Check your work with `cargo test -p slktr-core --test locale_gate`. On Windows you can also use `scripts/verify.ps1 -Package slktr-core -Filter locale`.

```json
"deck.replace_the_playing_track": "Replace the playing track",
```

### Values

A word in braces is a value that SLKTR fills in. Keep it exactly as it is. You can move it to another place in the sentence.

```json
"transfer.usb.copying_to": "COPYING TO {place}",
```

### One and many

A text that depends on a number has two entries. `.one` is for exactly 1, and `.other` is for every other number.

```json
"transfer.track_count.one": "{count} track",
"transfer.track_count.other": "{count} tracks",
```

## Names that stay the same

Do not translate these names: `MERGE`, `MIRROR`, `SLKTR`, `Rekordbox XML`, `Serato`, `Traktor NML`, `Engine DJ` and `M3U8`. Labels that DJ equipment shows in English everywhere, such as **CUE**, **SYNC** and **BPM**, also stay.

## What the check finds

- A text that is missing in Spanish, or that English does not have.
- A value that is missing, misspelled or added.
- A name that must stay the same, but was changed.
- An empty text, a name that is there twice, or a brace that is not closed.
- A label in capital letters that is much longer than in English. It may not fit on its button. Make it shorter. If you looked at it on the smallest window and it fits, add its name to `ROOM_FOR_MORE` in `crates/slktr-core/tests/locale_gate.rs`.

The message names the file and the text. Every pull request runs the same check. A missing text or a wrong value also stops the build.

## Add a text

1. Add it to `en.json` and `es.json` with the same name. Use small letters, with a dot after each group: `recording.status.ready`.
2. Use it in the code. The name becomes `TextKey::RecordingStatusReady`. A text with values becomes `say::RecordingStatusReady { … }`, with one field for each value.

If the code leaves out a value or uses a name that does not exist, it does not build.

## Add a language

1. Copy `en.json` to a file with the code of the language, for example `fr.json`.
2. Translate what you can, and delete the rest. SLKTR shows English for each text that is missing, and the build says how many there are.
3. Add the language to `Locale` in `crates/slktr-core/src/tooltips.rs`, and to `Locale` in `crates/slktr-ipc/src/protocol.rs`. The order after English is by file name.
4. Build. The compiler now stops at each place that must know the language: the language buttons in Settings, how large numbers are written, and the width of some buttons. Also search for `Locale::Es`, because a few widths ask only for Spanish.
5. When the translation is finished, add the code to `COMPLETE` in `crates/slktr-core/build/locales.rs`. From then on, a missing text is an error.

SLKTR supports languages with one or two plural forms. Languages with more, such as Polish or Arabic, need a change in the code first.

## What is not in these files

- **English errors.** The code makes an error in English, because logs and the command line show it too. The `reason.` texts find the translation by that English sentence. You can change the translation freely. To change the English, change the sentence in the code and in `en.json` together. A check names the text and the code file if they differ.
- **English names of controls and shortcuts.** The command line, saved shortcuts and MIDI mappings use them. They must be the same in `en.json` and in the code.
- **Names that are the same in every language,** such as skins, presets and mixing styles.
- **The command line, the tools for AI assistants, logs and reports.** They are always in English.
- **This manual.**

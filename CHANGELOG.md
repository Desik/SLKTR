# Changelog

## 0.2.5 - 2027-01-01

Record your sets, take your library anywhere and use SLKTR in Spanish.

This version passed its automated tests on Windows, macOS and Linux. They use made-up music, libraries and drives. No export was opened in another DJ program yet, and recordings, real Mixxx libraries and real Rekordbox USB drives were not tested on real equipment. LAME and FFmpeg were tried on Windows only. Keep a backup of your library, and try your own setup before a gig.

### Before you update

- SLKTR changes your library to a new format at the first start. It first saves a checked copy of the old library in `library.db.pre-v2`, in the settings folder.
- Version 0.2.4 cannot open the new library. To go back, [put the copy back](docs/troubleshooting.md#go-back-to-version-024). Changes you made in 0.2.5 are not in it.

### Language

- **SLKTR in Spanish.** Every screen, tooltip, message, error and Assisted Test now shows in Spanish when you choose **ES** in **Settings > Appearance**. The language changes at once, without a restart. Equipment labels such as **CUE**, **SYNC** and **ON** / **OFF** stay as they are on real gear.
- Screen readers also get the names of the controls in Spanish.
- **Help with the words.** All the text on the screen is now in two plain files, `locales/en.json` and `locales/es.json`. See [Translate SLKTR](docs/translations.md) to correct a word or add a language.
- If your settings have a language that this version does not know, SLKTR shows English and keeps your other settings.

### USB drives

- Copy music and M3U8 playlists to a USB drive. Add Rekordbox XML, Serato crates or both. Check space, changed names and player compatibility before copying. Resume after a stop without copying unchanged tracks again.
- Try experimental Engine DJ playlists by selecting **ENGINE DJ**. SLKTR skips Engine DJ on drives with a library it did not create.

### Recording

- **Record sets of any length.** The three-minute limit is gone. SLKTR writes to the drive while you play, until the drive is almost full.
- **Recover a recording after a crash.** SLKTR saves the recording to the drive while you play. After a crash, it offers what it saved at the next start. The last seconds can be missing.
- **See the space left.** The Recording page shows the file size, the space left and how long that lasts. SLKTR warns you before the drive is full.
- **Clear reasons.** If a recording stops by itself, SLKTR says why and keeps what it recorded. Audio lost to a slow drive becomes silence, so the timing stays right.
- **× asks first.** Deleting a recording with **×** now needs a confirmation.
- **Export as WAV, FLAC or MP3.** Your recording stays one continuous mix. Trim silence, set the highest level and make several files at once. SLKTR checks each file. The original stays until you delete it, and SLKTR warns you when it is your only full-quality copy.
- **Automatic tracklist.** SLKTR writes down the songs your audience hears and when each one starts. Change the names, then save the list as CUE, TXT or JSON.
- **Markers.** Press `Shift` + `M` or **MARK** to mark a moment, for example a song on vinyl.
- **Multitrack.** Also record the music and the mic separately, beside the full mix.
- **Quick Save.** Export with your last choices in one click. It always saves full quality before it deletes the original.
- **Use your own MP3 encoder.** Choose LAME or FFmpeg in **Settings > Recording** if you have one of them. SLKTR uses its built-in encoder if the program is missing or stops working, and tells you.
- **Keep mixing during an export.** Hide the window and follow the progress in the bottom bar.
- **Control it from outside.** Start, stop, mark and check a recording from the command line or an AI assistant.
- Recordings close to 4 GB become RF64 files, which some older programs cannot open.

### Library

- Run a library health scan to find missing or unreadable files, identical audio files, broken library references and stale artwork entries. Click a result to see the tracks behind it.
- Use **SMART RELINK** to review proposed matches for missing tracks before updating their paths.
- Use **MERGE DUPLICATES** to combine library entries for identical files. Crates, tags and hot cues are kept, and the audio files stay on your disk.
- Run the optional **DEEP AUDIO AUDIT** to see which tracks may have limited high frequencies.
- Use the new **Backup** page in Settings to save a backup as a ZIP archive or a folder. It lists your five newest backups, so you can restore one with a click. You review its contents before it replaces your library and any settings it includes.
- **RESET LIBRARY** saves a backup before clearing the library.
- Clearing **PLAYED** marks, resetting the library and removing a folder now ask you to confirm in a dialog.
- SLKTR backs up the library before large changes, such as adding a folder or importing crates. It keeps the newest 10 backups. In Settings you can choose 2, 5, 10, 25 or all.
- **Safer Rekordbox imports.** Memory cues no longer land on pad 1. Songs from streaming services are skipped with a message, and a damaged or cut-off file imports nothing.
- **Import from more programs.** SLKTR now reads the whole library of Serato, Traktor, Engine DJ, VirtualDJ, Mixxx and Apple Music, beside Rekordbox and playlists. It finds libraries on your computer and drives when you open the window.
- **Rekordbox USB drives.** Import a drive that you prepared for Pioneer players, with its playlists, beat grids and hot cues. The tracks play while the drive is connected. SLKTR still knows the drive when its letter changes. OneLibrary drives are not supported yet.
- **See it before it happens.** A review shows what is new, updated or missing. **MERGE** removes nothing. **MIRROR** also removes what the source no longer has, shows it in red and asks twice before a large removal.
- **Play history.** SLKTR saves how often and when you last played a track, and keeps it after a restart. **MIRROR** keeps the tracks that you played, and exports to Rekordbox and Traktor include the number of plays. **CLEAR PLAYED** resets only the marks that AutoDJ uses.
- A deck and the automatic tracklist now use the title from your library when the music file has none.
- Playlists whose names differ only in capital letters each get their own M3U8 file, also in Greek.
- **RE-IMPORT in one click.** SLKTR remembers your sources and tells you when one has changed.
- **Export your crates** for Rekordbox, Serato, Traktor or as M3U8 playlists. **LEFT OUT** names what the other program will not get. Serato crates are copied before they are replaced.
- **Cues for Serato.** If you turn it on, an export also saves your hot cues and loops in the music files. It is off by default, asks first and has no undo.
- Check, back up, restore, import and export the library from the command line or an AI assistant.
- Playlists in older text formats now keep accented letters.
- **More Serato cues.** SLKTR now also reads the hot cues that Serato saved in FLAC and Ogg files. Reading them does not change your music files.
- **Serato crates keep their order.** A crate inside another crate appears in its folder, and a song that is in a crate twice stays there twice.

## 0.2.4 - 2026-12-30

Cleaner and safer sound, a reworked tape echo and reverb, voice effects for the microphone, and presets for more kinds of DJ set.

### Sound and headroom

- **No added delay at the end of the path.** The new limiter catches peaks at once and rounds them softly. Its ceiling is now `-1.0 dBFS` (it was `-0.3 dBFS`).
- **See the limiter work.** A **LIM** / **GR** bar beside **MASTER** lights when it turns peaks down.
- **No DC offset.** A `10 Hz` filter on the master removes it.
- **One clean signal.** The meters, the recording, the main output and the master side of your headphones take the same limited sound.
- **Safer booth.** Turning the booth up to `+6 dB` now rounds loud peaks off instead of clipping them.
- **Smoother changes.** Aux Punch filters and isolator crossovers glide when you move them.

### Aux Punch

- **No clicks.** Each punch fades in and out over 8 ms.
- **Your voice too.** An open microphone goes into Aux Punch, so you can throw a word into the echo.
- **Turning Aux Punch off** no longer pushes the echo and reverb sends to full.

### Tape Echo and Reverb

- **TAPE or CLEAN.** Choose whether a change of echo time bends the pitch or moves to the new time cleanly.
- **Tighter repeats.** The repeats keep from `135 Hz` up to at most `5.5 kHz`, with warmer tape clipping. High feedback builds and settles without running wild.
- **A new echo panel.** A **TAP** pad and one column for **TAPE** / **CLEAN**, **CLK**, **SYNC**, the beat length and **PP**.
- **Turning the echo off** drains a runaway loop.
- **Clearer reverb.** The reverb return leaves out bass below `170 Hz`. **TONE** now works on **ROOM**, long washes stay under control, and switching **SPRING** / **ROOM** leaves no old tail behind.

### Dub Filter and Dub Siren

- **High resonance is easier to handle.** The filter turns itself down as **RES** goes up and holds back the sharpest peaks.
- **Matched siren waves.** All five play at a similar level, and switching or retriggering does not click.

### Microphone

- **PITCH and VOICE.** Shift your voice up or down by up to 12 semitones, or add a megaphone sound.
- **New wide panel.** Two rows of five knobs, the talkover amount above **MUTE**, and a clip light that stays on until you click it.
- **Smoother talkover.** The music dips quickly, holds through pauses and comes back gently.

### Presets

- **Full sounds:** **Default**, **Open Format**, **House / Techno**, **Hip-Hop / Scratch**, **Latin / Sonidero**, **Bass / EDM** and **Reggae / Dub**. They replace **Heavy Dub**, **Siren / FX Ready**, **Sound System** and **Steppers / Club**.
- **Microphone:** **Default**, **Broadcast**, **Club Hype**, **Dub MC**, **Sonidero Clásico**, **Sonidero Profundo** and **Megaphone**.
- **Effects:** new echo, reverb, filter and siren presets, and fewer near-duplicates. A favorite for a removed or renamed preset is dropped.

### Command line, MIDI and assistants

- `slktr-cli fx set --echo-time-mode tape|clean`, and `slktr-cli mic set --pitch-st` and `--voice-filter`.
- `slktr_fx_set` and `slktr_mic_set` take `echo_time_mode`, `pitch_st` and `voice_filter`. The status calls report them.
- MIDI Learn works for **TAPE** / **CLEAN**, **PITCH** and **VOICE**. **Echo TAPE or CLEAN** can have a keyboard shortcut.
- `ParamId::COUNT` is 249. The new ones are `echo_time_mode`, `mic_pitch` and `mic_voice_filter`.

### Known limits

- **Not tested on real equipment yet.** Everything in this version was checked with simulated sound and devices.

## 0.2.3 - 2026-12-29

All settings in one place, your own keyboard shortcuts, a screen you can arrange, skin files, and MIDI and **LIVE** inputs that reconnect.

### Settings and keybinds

- **Settings.** The **SETTINGS** (`≡`) button, or `Ctrl`/`Cmd` + `,`, opens a window over the decks. It covers **Audio Routing**, **Recording**, **Decks & Mixer**, **DVS**, **MIDI**, **Keybinds**, **Appearance**, **Layout**, **Library**, **Performance**, **Diagnostics** and **About**. You can drag it and search its sections.
- **`≡` now opens Settings.** The old menu and the old audio and timecode windows are gone. Their controls are in Settings. Press `F11` for full screen. **AUTO** and **MIX** still open from the top bar.
- **A tidier top bar.** New icons, **KEY** beside **MIDI**, and **LIBRARY**, **CONSOLE**, **SAMPLER** and **MIC** in that order. On a small window, the deck and mode buttons read **1**, **2**, **SEL** and **DJ**. A dot on **MIC** shows that the microphone is on.
- **KEY mode.** Set keyboard shortcuts by clicking controls on the console. Controls you can set get an amber tint, and four corner brackets mark the one you chose. **MIDI Learn** marks controls the same way in teal.
- **Unapplied audio changes are safe.** Settings stays open on **Audio Routing** until you press **APPLY** or **REVERT**.
- **Your own keys.** Change or remove keyboard shortcuts in **Keybinds**. If a key is already used, choose **Swap** or **Cancel**. **Reset All** brings the starting keys back. Tooltips show your keys in English and Spanish.
- **More on screen.** Booth gain (-24 to +6 dB) and the timecode **Lead-in**, **Signal-Loss Hold** and **Auto Re-Lock** no longer need the command line.
- **One file for your setup.** **Diagnostics** can export and import `slktr-settings.json`. It holds your settings, keys, layout, sound preset, MIDI mappings and skins. It does not hold your music library. SLKTR backs up your current files before an import. Imported audio devices wait for **APPLY**.

### Console layout and skins

- **Mirrored Decks.** Turn it on to mirror the controls of Deck B. The decks and mixer stay in the same place, and both waveforms still run from left to right.
- **Arrange the rest.** Change the order of **Library**, **FX Rack** and **Sampler**, and show or hide each one. Change the order of the effect units and the microphone. **Reset layout** puts everything back.
- **Skin files.** The four skins are now JSON files. Put your own `.json` file in the skins folder and pick it in the **Custom** slot under **Appearance**. A faulty file falls back to **MATTE** and shows a warning in **Diagnostics**.

### Mixer and turntables

- **Vinyl start and brake.** **PLAY** now speeds up and **PAUSE** slows down like a turntable. The times start at 10 ms and 80 ms. Set your own, also for the backspin, under **Decks & Mixer**. Cue jumps stay instant.
- **Crossfader cut-in.** Choose how far the crossfader moves before the other deck is heard, from 0 to 25%. It starts at 1%.
- **Your own crossovers.** Set the split points of the sound bands. They are kept after a restart.
- **Starting choices.** SLKTR remembers the pitch range (±8% or ±12%), the crossfader curve and split-mono cue, wherever you change them.
- **One card for the sound bands.** The isolator mode, the crossovers and a preview are together on **Decks & Mixer**.
- **DVS, one deck at a time.** **Deck A | Deck B** chooses the deck, so its scope and settings have room.

### Microphone

- **Six voice presets:** **Default**, **Voice**, **Warm**, **Bright**, **Dub Echo** and **Space**.
- **LIVE comes back.** If the device of a **LIVE** deck is unplugged, the deck stays on **LIVE**, silent. It resumes on the same channels when the device returns.

### Dub Filter

- **DRIVE** adds warm saturation to the sound that goes into the filter.
- **RATE** and **DEPTH** make the filter sweep by itself. Choose a **SINE**, **TRI**, **SAW** or **SQR** wave.
- **SYNC** locks the sweep to the beat, from 4 beats to 1/16 of a beat.
- **MIX** blends the clean sound with the filtered sound.
- At the start, **DRIVE** and **DEPTH** are at 0% and **MIX** is at 100%, so the filter sounds as it did before.

### MIDI and diagnostics

- **Plug in at any time.** SLKTR finds your controller again after you unplug it, or when you plug it in after SLKTR starts. Its lights come back.
- **MIDI in Settings.** Choose the input and output ports, turn LEDs on or off, and save your own named setups.
- **Controller check.** See the channel, control, value and target of what you just moved.
- **Better MIDI Learn.** Choose **14-BIT** and the type of endless encoder for new mappings. SLKTR remembers both.
- **Full words.** The MIDI row now says **Default**, **Save**, **Load**, **Export** and **Import**, not **DEF**, **SAV**, **LOD**, **EXP** and **IMP**.
- **Diagnostics.** See your sound engine, delay, dropouts, MIDI, timecode and recent warnings. **Copy Diagnostic Details** and **Export Log File** make a text report, with your home folder hidden. **Assisted Test** runs the 23 guided equipment tests inside SLKTR, with the same result files as `slktr-cli test`. **Restore** or **Keep mine** settles a setting that a test left changed.
- **Performance.** Cap how often waveforms redraw (**30 fps**, **60 fps** or **Display rate**), redraw less while minimized, pause hidden previews and see the live render budget. These change the screen only: MIDI, timecode and AutoDJ respond as fast as before.

### Fixed

- **Lights no longer stay on** after you switch MIDI presets, change the output or close SLKTR.
- **ABS works when you choose it again** after a cue or jump changed the deck to **REL**.
- **Sticker Lock** no longer subtracts the lead-in twice.
- **Auto-Calibrate Input** stops with **No steady signal** after 5 seconds without a signal, instead of staying at 0%.
- **A broken skin file** is now named in **Diagnostics**.
- **Spanish tooltips** cover the top bar, the microphone and Settings.
- **The preset name is right** after you load or import a mapping.
- **MIDI no longer stalls the screen** while SLKTR looks for your controller.
- **Fewer surprise shortcuts.** `F11` does nothing while you type, keys do not act on the decks while a menu is open, and a held key no longer flips a switch again and again. `Shift` no longer sticks after you switch windows.
- **Ctrl+F while naming a new crate** no longer leaves the crate half made.
- **Skin colors.** Tooltips and the timecode meter now use the colors of your skin.
- **The CUE tooltip** no longer disagrees with its keys.

### For developers

- **One action table.** `slktr-core::actions` names every action with its default key and MIDI action. The keyboard, Keybinds and the `slktr-cli` MIDI labels use it. MIDI mapping files stay at version 3.
- **Parameters.** `ParamId::COUNT` is 246. The new ones are `crossfader_cut_in`, `vinyl_start`, `vinyl_brake`, `filter_drive`, `filter_lfo_rate`, `filter_lfo_depth`, `filter_mix`, `filter_lfo_sync` and `filter_lfo_wave`.
- **`slktr-ui`.** Skin loading (`skin.rs` and four JSON files), Settings controls (`settings.rs`) and a **SETTINGS** tab in the gallery. The crate still depends on no other SLKTR crate.
- **Tests.** The zero-allocation test now runs the real mixer. The repository checks also read subfolders of the UI code.

### Known limits

- **Not tested on real equipment yet.** Everything in this version was checked with simulated sound and devices. These are waiting for Desik's hardware pass:
  - **Real audio interfaces:** reconnecting **LIVE**, Booth gain, routing changes, the crossfader cut-in, vinyl ramps and custom crossovers.
  - **MIDI:** unplugging and plugging in a controller, lights after a preset change, 14-bit and endless encoders.
  - **Real turntables:** timecode tracking, the calibration scopes, **Sticker Lock** and the recovery settings.
  - **macOS and Linux:** the first start on a real computer.
  - **Guided tests:** all 23 are still open.
- **No Accessibility page yet** in Settings.
- **No skin editor.** Make or change a skin file in a text editor.

## 0.2.2 - 2026-12-28

A volume fader for each deck, three isolator modes, tracks that wait for **PLAY**, normal records without timecode, and a guided test for your own equipment.

### Mixer

- **Separate GAIN and volume.** Each deck now has a trim (**GAIN**) and a channel fader (**A VOL** / **B VOL**). They were one control before. **GAIN** goes from -12 to +12 dB and works before the sound bands and headphones.
- **A VOL and B VOL now stop at 0 dB.** They used to go up to +12 dB. That boost is now on **GAIN**. The bottom is silent, for the effects too, while your headphones still play the deck.
- **GAIN | VOL switch.** Choose which one each deck's top-right knob controls. SLKTR remembers it. A pulsing yellow **VOL** and a yellow mark on the crossfader button warn you when a deck's volume is down and its fader is hidden. Double-click **VOL** to return to normal volume.
- **Three isolator modes.** Choose **SYSTEM** (4 bands, up to +12 dB), **CLUB** (4 bands, up to +6 dB) or **STANDARD** (3 bands, up to +6 dB) in the menu, or with `slktr-cli settings set --isolator-mode`. **SYSTEM** has the same bands and range as before.
- **0 dB is straight up.** The sound band knobs and **GAIN** are now normal at 12 o'clock.

### Loading and library

- **Tracks always wait for PLAY.** **A**, **B**, `Enter`, the right-click menu, the queue and files dropped from your computer used to start the deck. Now every track you load waits, as with a double-click. **PREV**, **NEXT** and AutoDJ still start the next track. If you pick another track while one is loading, the newest one wins.
- **See where Enter loads.** With two decks on screen, the library heading shows **ENTER** and the deck. Click it to change the deck.
- **RELINK works for all missing tracks.** Tracks from your own folders now show **MISSING** and can be found again, with their cues, tags, crates and place in the queue.
- **Half and double BPM.** Right-click a track and choose **×0.5**, **×1** or **×2**.
- **Key names.** Choose **STANDARD**, **CAMELOT** or **OPEN KEY** in the menu.
- **Clear PLAYED.** The arrow beside **AUTO** opens a **CLEAR** button, so AutoDJ can play those tracks again. A track now counts as played when it plays, not when it loads.
- **Auto loop key.** `N` starts or stops the auto loop on Deck A, and `Shift` + `N` on Deck B.
- **Your User sound is protected.** **Save** asks before it replaces the sound you saved. **New** and **Export** no longer replace it.

### Turntables

- **RIAA on LIVE decks.** Play a normal record from a turntable on a line input without **ENABLE DVS**. The new **RIAA** button is between **HPF** and **WIDTH**. It is off at every start, and **RESET** turns it off. Leave it off with a phono input or preamp. The interface must supply the gain.
- **Turntables come back.** If your interface is unplugged while a deck is on **ABS**, **REL** or **THRU**, SLKTR finds it again within a few seconds. Before, you had to change the mode and back. SLKTR never uses another device in its place. Tested with simulated devices only.

### MIDI

- **Older setups are updated when loaded.** Faders and knobs assigned to a deck's **GAIN** now move its volume. Endless knobs stay on **GAIN**. The generic 2-deck preset's band knobs are now 0 dB in the middle.
- **A bumped fader no longer stops AutoDJ.** With **PICKUP** on, a knob or fader stops AutoDJ only after it reaches the value on screen.
- **Two controls for one setting** no longer make it jump with **PICKUP** on.
- **Newly assigned band knobs** are 0 dB in the middle (CC value 64). The **8-Fader Console** preset keeps its fader positions, and its CC 2 now moves **B VOL**.

### Test your equipment

- **Guided equipment test.** Type `slktr-cli test` while SLKTR is open. It checks your interface, headphones, controller and turntables, one step at a time. SLKTR measures what it can and asks you about the rest. It puts back every setting it changes. You can stop and continue later. The report stays on your computer. See **Test Your Equipment** in the manual.
- **See what a controller sends.** `slktr-cli midi monitor` shows each control you move, the setting it changes and whether **PICKUP** holds it back.
- **More in the status.** `slktr-cli deck status` now shows **GAIN**, volume, sound bands, headphone cue and the `LIVE` settings.
- **For AI assistants.** `slktr-mcp` has seven new tools for the same tests and the MIDI messages.

### Fixed

- **No pause on PREV and NEXT.** With the library sorted by **TIME**, loading a track with a new length no longer stops the screen for a moment.
- **Dropouts are counted on Windows.** The count in `slktr-cli audio status` always stayed at 0. It now works with ASIO and with normal Windows devices. With **System Default** it is a minimum, because very short gaps cannot be seen there.
- **Smoother screen during analysis.** SLKTR counted every smart crate again after each analyzed track. Now it does this in groups, so a count can be up to two seconds behind.
- **Two layout faults in small windows.** The **RES** and **MIX** values no longer sit on a line, and the input format on **LIVE** decks no longer covers the device list.
- **Cues survive a moved file.** Rescanning a folder deleted the cues, grid and tempo of tracks that were no longer there.
- **Tone knobs show their real lowest value.** The microphone **LOW** and **HIGH** knobs showed `−∞ dB` at -12 dB.

### For developers

- **All shared drawing code is in `slktr-ui`.** Buttons, preset pills, badges, toggles, warning labels, platters and transport controls moved out of the app. The crate still depends on Rune only.
- **The gallery has four tabs.** **MODULES** shows complete parts of the app. **MORPH / GRID** shows them at several widths, as strips, cards and slots.
- **New crate `slktr-hwtest`.** It holds the equipment tests, their measurements and the report. `slktr-cli` and `slktr-mcp` both use it.
- **More methods and tools.** The local connection has 38 methods (was 36) and `slktr-mcp` has 47 tools (was 40). New: `midi.monitor` and `midi.targets`.
- **Control-vinyl recordings.** `scripts/verify.ps1 -DvsFixtures <folder>` runs the timecode checks on real recordings.

### Known limits

- **Not tested on real equipment yet.** Everything in this version was checked with simulated sound and devices. These 23 tests are open, and `slktr-cli test` guides you through most of them:
  - **Sound:** dropout counts with ASIO, a chosen Windows device and **System Default**; headphones with a deck's volume down; clicks when the isolator mode changes; the jump in level after a double-click on **VOL**; split headphones with a splitter cable.
  - **MIDI:** volume faders, the middle of band knobs, **PICKUP** after a mode change, older mappings, the load button, a bumped fader during AutoDJ, and two controls for one setting.
  - **Turntables:** **RIAA** on **LIVE**, a timecode interface or a **LIVE** interface that is unplugged, Sticker Lock, and four recordings of real control vinyl.
  - **Library and computers:** loading in every way, **RELINK** with a real folder, and the first start on a new Mac and Linux computer.
- **System Default uses a short sound queue (12 ms).** Its dropout count is a minimum, because very short gaps cannot be seen there. If you hear gaps, choose your device in the audio window.
- **A LIVE deck does not come back by itself.** If its device is unplugged, the deck goes to **FILE**. Plug it in and choose **LIVE** again.
- **GAIN on a LIVE deck adds 12 dB at most.** A turntable without a preamp needs more level from your interface.

## 0.2.1 - 2026-12-28

ASIO on Windows, 44.1 kHz playback, effect presets with favorites, smoother waveforms and clearer names.

### Audio devices and sample rate

- **44.1 kHz or 48 kHz.** Choose the rate in the **RATE** row of **AUDIO I/O & CHANNEL MATRIX**; 48 kHz stays the default. Changing the rate while playing pauses the sound for a moment. Tracks keep their place, speed, loops and sync, but echo tails and playing pads stop. You cannot change the rate while recording. Loaded tracks keep playing; load them again for the best quality. 88.2 and 96 kHz are shown but cannot be chosen. If the device refuses the rate, SLKTR uses the other one, says so and keeps your choice.
- **ASIO on Windows, built in and experimental.** Choose an installed ASIO driver for the main output; **WASAPI** stays the default. **CUE** and **BOOTH** can use other pairs of the same driver or a normal Windows device. Deck, mic and timecode inputs stay on WASAPI. SLKTR lists installed drivers without loading them, loads only the one you choose and checks the driver before **APPLY** is available. SLKTR does not install drivers.
- **ASIO crash guard.** If SLKTR closes while a saved ASIO driver is starting, that driver is skipped at every launch. SLKTR uses **System Default** and says why. **APPLY** (even with unchanged settings), choosing an output in the menu or `audio set` (anything except booth level alone) tries it again.
- **Device buttons open lists.** Every device button in the audio window opens a list of devices. A click no longer goes straight to the next device.

### Waveforms and decks

- **Smoother, clearer waveforms.** The **WAVEFORM** menu row offers `MONO` or `3-BAND`, and `CONT` or `BARS` (default: `MONO` and `BARS`). The **WAVE COLORS** row offers `RGB`, `RBX`, `DUB`, `COOL` and `IR` and colors the 3-band view. SLKTR remembers all of these choices. In 3-band view, a band you cut or hold dims in the waveform.
- **Knob rings.** Every knob shows its level as a colored ring.

### Effects

- **Effect presets.** Each effect has one **PRESET** button in place of the old arrows, showing the preset name or **PRESET** when none is chosen. Click it for the list, right-click for the next preset, `Shift`+right-click for the previous one, or use the mouse wheel over it. A mark shows when you changed the sound.
- **Favorite presets.** Click the star beside a preset in the list to add it. It gets a number, and a numbered button appears beside the effect name: up to 3 for TAPE ECHO and 4 for the other effects. With no favorites, there are no buttons. Favorites are saved.
- **Default preset.** Every list starts with **Default**, which resets that effect. TAPE ECHO, REVERB and DUB FILTER each have 7 choices, and DUB SIREN has 21 (20 siren sounds plus **Default**).
- **New effect layouts.** TAPE ECHO groups **SYNC**, `1/8D`, `TAP` and `PP` in one block and moves `CLK` to the header beside the preset. DUB SIREN puts **FIRE** with **LATCH** below and labels the wave buttons `OSC` and `LFO`. Effects that are off are dimmed.
- **Dub Filter starts on, but neutral.** It starts **ON** with **CUT** at 20 kHz, so it does not change the sound until you turn **CUT**.

### Library, MIDI and menu

- **MIDI Learn in one row.** MIDI Learn is now one row at the bottom of the window, left of **REC**, and it no longer pushes the panels up. The controller preset is a list, and the buttons are still `DEF`, `SAV`, `LOD`, `EXP` and `IMP`.
- **HELP / MANUAL.** The new **HELP / MANUAL** item in the menu opens `Manual.html` offline. If the file is missing, it opens the online manual.
- **PREPARE is now QUEUE.** The list is now **QUEUE**, the button beside a track is `+Q` (was `+P`), and the right-click item is **Add to Queue**.
- **STOP ALL is now STOP PADS.** The sampler's stop button is labeled **STOP PADS**.
- **RASTA is now REGGAE.** The skin has a new name. If you used it, SLKTR still starts with it.
- **Tooltip corrections.** The loop tooltip now explains that `L` and `O` repeat the whole track, while the button repeats beats. The update tooltip says checks run once a day. Both are fixed in English and Spanish.

### Command line and AI assistants

- **Sample rate from scripts.** `slktr-cli audio set --rate 44100|48000` and the same rate setting in the `slktr_audio_set` MCP tool set the sample rate. The number of methods and tools is unchanged: 36 and 40.

### For developers

- **UI crate.** The knobs, faders, meters, waveforms and skins now live in the `slktr-ui` crate, with a `gallery` example that has **CONTROLS** and **WAVEFORMS** tabs. The README explains the gallery and `scripts/dev-gallery.ps1`.
- **ASIO Cargo features.** `asio-new` is on by default and builds the built-in ASIO backend for Windows with no extra tools. `asio` is opt-in and needs LLVM/Clang and the Steinberg ASIO SDK; it has not been tested. To compile the classic backend too, run `scripts/verify.ps1 -AsioLegacy` or `scripts/build-release.ps1 -AsioLegacy`.

### Fixes

- **Output settings stay after a restart.** 0.2.0 forgot the channel pairs, cue on the main device and buffer size at restart, though the window still showed the saved values. They are now kept.
- **PREV / NEXT no longer freeze the window.** A big library (tested with 15,081 tracks) no longer stalls the window, and you can press the buttons several times quickly.
- **Small windows.** On small laptop windows, controls in the library, sidebar and mixer no longer overlap or get cut off, and the mic input list opens in the right place.

### Known issues

- **PREV / NEXT can pause briefly on a TIME sort.** When the library is sorted by TIME and a track's length is new, the buttons can pause for a moment.
- **An ASIO driver that crashes can close SLKTR.** The crash guard then skips it at the next start.
- **ASIO dropouts are not counted.** With ASIO, the dropout count stays at 0 even if you hear a gap.
- **ASIO is for outputs only.** Deck, mic and timecode inputs use normal Windows devices.

## 0.2.0 - 2026-12-26

Multi-channel audio routing, opt-in pure-Rust timecode vinyl (DVS) with real-vinyl `THRU`, bidirectional MIDI controller feedback, OS drag-and-drop, English/Spanish hover tooltips, and hardware-faithful deck polish.

### Multi-channel audio

- **Master, Cue and Booth outputs.** Open **AUDIO I/O & CHANNEL MATRIX** from the menu to give each output its own stereo pair (`1/2`, `3/4`, `5/6` and so on), on one interface or on separate devices. SLKTR refuses pairs that overlap.
- **Inputs from any stereo pair.** Deck A, Deck B and the Mic each choose a device and a channel pair, and can share one interface.
- **Safer device changes.** If an output disconnects, SLKTR falls back but keeps your chosen routing, and returns to the output when you reconnect it. Short dropouts are counted and no longer treated as a lost device. Two identical interfaces now stay separate.
- **Buffer size and status.** Choose 64 to 1024 frames and see the device state, buffer length and sample rates. The engine runs at 48 kHz only, and other rates are dimmed.
- **Cue stays out of the main outputs.** A separate headphone device no longer also sends cue to main channels 3/4.
- **ASIO for people who build SLKTR.** The optional `asio` Cargo feature needs the Steinberg ASIO SDK. Release downloads use WASAPI on Windows.

### Timecode vinyl (DVS)

- **Timecode decoder.** Written in Rust, with settings for Serato vinyl and CD, Traktor vinyl and MixVibes vinyl. Traktor MK2 vinyl works for speed only (REL).
- **Opt-in DVS feature gate.** DVS is off by default (`ENABLE DVS` in the General menu, or `slktr-cli dvs set a --dvs-enabled true`). While off, Row 1 keeps `[FILE | LIVE]`, the DVS mode dropdown, Row 2 signal meter and `CAL` stay hidden, and both decks remain in `INT`; turning DVS off returns both decks to `INT` and closes the scope.
- **Scope and calibration.** Open **CAL** on a deck to see the live Lissajous scope, levels, phase, RPM and pitch. A two-second calibration recommends the input gain and threshold.
- **Software RIAA.** Correct the tone of a turntable connected to a line input without a phono preamp, with `-24` to `+48 dB` of input gain.
- **Deck modes.** Choose `INT`, `ABS`, `REL` or `THRU` for each deck. `ABS` and `REL` play the loaded track from the record, and `THRU` plays the record itself through the deck's channel. The deck stays on **FILE**, and saved modes open their inputs when SLKTR starts.
- **Signal loss.** Choose fallback, hold or stop for when the signal is lost.
- **Sticker Lock.** In the scope window, `SET STICKER LOCK` anchors `ABS` timecode to the record position under the needle, and `RESET` returns the anchor to the start of the record. Set it from a script with `--lead-in-offset` (`0` to `3600` seconds). `REL` is not affected.

### MIDI controllers

- **Smoother faders and encoders.** Added 14-bit CC pairs, pitch bend and three relative encoder formats. MIDI Learn detects 14-bit pairs by itself. The old 14-bit filter, which could silence unrelated controls, is gone.
- **Controller lights.** SLKTR sends play, cue, loop, hot cue, DVS mode, sync and other states back to the controller.
- **Presets.** Load the 8-Fader Console, Reloop RP-8000 MK2 or Generic 2-Deck Controller preset, or save your own as JSON. The RP-8000 MK2 preset was tested on the real controller.
- **Clearer MIDI Learn.** The learn bar shows the current mapping and has preset, `PICKUP` (soft takeover) and `LED` controls. DVS modes can be learned.
- **Mapping schema 3.** Older mapping files still load. Older versions of SLKTR cannot read files saved by 0.2.0.

### Control from outside the app (`slktr-cli` and `slktr-mcp`)

- **Audio, DVS, MIDI, settings and update commands.** Added `slktr-cli audio`, `slktr-cli dvs`, `slktr-cli midi`, `slktr-cli settings status|set` and `slktr-cli update [--check]`, 21 new JSON-RPC methods (36 in total) and 21 new MCP tools (40 in total).
- **Tooltip settings from outside the app.** `app.settings` and `app.set`, `slktr-cli settings` and the `slktr_app_settings` and `slktr_app_set` MCP tools read and change the tooltip detail level and tooltip language (`en` or `es`). `app.status` and `slktr_status` also report both settings.
- **Protection while playing.** `slktr-cli audio set` and `slktr_audio_set` refuse routing changes that would interrupt a playing deck unless you add `--force` or `force: true`. A change to the booth gain alone always applies.
- **Live timecode readings.** `slktr-cli dvs telemetry <a|b> --watch` prints about ten lines a second. Telemetry reports the raw record position and the position after lead-in and Sticker Lock offsets.
- **Fuller status.** App status now includes the tooltip mode and language, audio routing and cached update availability, and deck status includes the DVS mode and lock state.

### Interface, drag-and-drop and updates

- **Background update checker.** Checks the website's static `latest.json` file first and falls back to the GitHub Releases API if that file cannot be fetched or read. Checks run on a background thread with a 24-hour local cache and silent offline failure. Shows a compact header pill when a newer release is available, with **CHECK FOR UPDATES**, **CHECK NOW** and **VIEW** in the General menu.
- **Quieter audio changes.** Applying audio settings or switching devices fades active outputs out over 8 ms before streams change, and new streams fade in over 8 ms, so live speakers do not get a click.
- **Audio devices scan without freezing the window.** Device lists load on a background thread and update when the scan finishes. Asking for another scan while one is running shares the scan already in progress.
- **Audio I/O & DVS modal polish.** Opaque modal cards without open/close bleed-through, channel pairs disabled beyond each device's actual channel count, unified live engine status badge, single `RESCAN DEVICES` button, and ellipsis truncation on long deck titles.
- **OS file-explorer drag-and-drop.** Drag audio files onto Deck A/B to load immediately, or drop files and folders onto the library table, crates, or queue with full-perimeter drop highlights and no splitter dead zones.
- **Hardware-faithful deck header and transport.** Responsive deck identity keeps a locked `26 + 2 + 26 px` (`54 px`) two-row header footprint with DVS off or on: wide windows (`>= 1480 px`) show a `52×52` rotating platter plus baseline-aligned bold `DECK A` / `DECK B` beside the title; narrow windows (`< 1480 px`) split the left rail into exact `26 px` `A`/`B` and `26 px` `24×24` platter cells aligned with Row 1 and Row 2. DVS-off `FILE` decks use a classic solid deck-accent platter, DVS-on decks use a flat matte-black state-ring platter, and `LIVE` / `THRU` decks show a matte-black sonar dot indicator (deck accent for `LIVE`, amber for `THRU`). While DVS is on, Row 1 replaces `[FILE | LIVE]` with a compact colored DVS mode dropdown (`INT ▾` / `ABS ▾` / `REL ▾` / `THRU ▾`, 80 px popover) that never pulses or turns fault red or amber; Row 2 vertically centers metadata, the recessed five-bar signal meter, and colored-border `Q`, `SYNC`, and `MASTER` buttons with no phantom beat-pulse box when inactive; the right column locks `GAIN` (`28 px`) larger than `ZOOM` (`20 px`) and puts `KEY` below `+0.0%`; and the top-right `MIC` button matches `LIBRARY`, `CONSOLE`, and `SAMPLER` with purple border/fill parity.
- **Non-redundant DVS cues (one job per element, one pulse max).** The solid platter ring shows locked (deck colour), stopped/idle/LIVE/THRU (dimmed), signal lost (pulsing solid red, the only pulse on a fault) and `FALLBACK INT` (static amber). Row 2's clickable recessed five-bar signal meter is visible in `INT`, `ABS` and `REL` (hidden in `THRU`, `LIVE`, and when DVS is off) and stays meter-only: 1–5 deck-accent bars lit by quality while locked, or all five bars unlit when idle, stopped or lost. The waveform bottom-center slot between the timestamps shows muted `0 RPM` when stopped in `ABS`/`REL`, stays blank while spinning, and switches to a flat borderless static alert strip (`SIGNAL LOST | CAL` or `FALLBACK INT | RE-LOCK | INT`) on fault or rescue. PLAY pulses calmly only when loaded and paused in `FILE` / `INT` (amber when paused in `FALLBACK INT`), stays solid when playing, and dims when overridden; overridden pitch and `SYNC` controls dim.
- **Hover tooltips (Detailed / Simple / Off) in English and Spanish.** Hover over any control for 400 ms to see a dark tooltip card, kept inside the window, with its name, plain-language description, and keyboard shortcut. Tooltips dismiss immediately on click, drag, scroll wheel, or key press so they stay out of your way while mixing. Switch between **DETAILED**, **SIMPLE**, and **OFF** under **TOOLTIPS**, and choose **EN** or **ES** under **LANGUAGE**, in the General menu (saved in `settings.json`). Every control has Spanish text; shortcuts stay the same, and hardware faceplate labels stay in universal English.

### Known issues

- **Sticker Lock is not yet tested on a real turntable.** It was added after the hardware tests and checked with simulated audio only. Timecode, `THRU` and multi-channel audio were tested on real equipment.
- **A lost turntable input does not come back by itself.** Reconnect it, then set the deck's DVS mode to `INT` and back.

### Documentation

- **New guide.** Added [Hardware I/O and DVS](https://github.com/Desik/SLKTR/blob/v0.2.0/docs/hardware-io-and-dvs.md), and updated the Getting Started, Controls and MIDI, CLI and MCP guides and the README.

## 0.1.9 - 2026-12-24

### Mic Channel

- **Dedicated Mic strip and capture stream.** Toggle the `MIC` strip from the top bar to open a full preamp with its own `CaptureState` (isolated from Deck A and Deck B LIVE inputs, or sharing the hardware stream if the same device is chosen). The chosen input device persists in `settings.json`.
- **Preamp, EQ, Mute and Push-to-Talk.** Control Enable, Gain/Trim (`-60` to `+12 dB`, also linked to the center Master `MIC` knob), a 12 dB/oct HPF (`OFF` or `20–300 Hz`), 2-band vocal shelf EQ (`180 Hz` low and `4.5 kHz` high), click-free `MUTE`, momentary `PTT`, and live Peak/RMS metering.
- **Talkover ducking.** Enable Talkover with configurable `DEPTH` (`-24` to `0 dB`), `THRESH` (`-48` to `-6 dB`) and live ducking readout. Talkover ducks Decks A/B, Sampler dry and FX-OFF clean bypass while leaving Mic Direct, Dub Siren and FX returns unducked.
- **Post-mute FX sends and routing.** Mic Echo and Reverb sends tap post-fader and post-mute so existing tails decay naturally when you mute or release `PTT`. Mic Direct rejoins after the Dub Filter and Colour Filter, before Bus Glue and the Lookahead Limiter.

### Sound System FX Rack

- **Unified stereo Send/Return FX bus.** Decks A/B, Mic, Dub Siren, Sampler and Aux Punch feed a single pure-Rust `SoundSystemFxRack` with Tape Echo and Spring/Room Reverb.
- **Tape Echo upgrades.** Added tape saturation (`SAT`), stereo ping-pong (`PP`) and one-way echo-to-reverb cross-feed (`→VERB`) with bounded feedback stability.
- **Reverb and Master Return controls.** Added Spring Reverb damping, stereo pre-delay (`PRE`, `0–120 ms`), a wet return 12 dB/oct HPF (`HPF`, default `80 Hz`), master FX return level (`FX LVL`) and click-free return kill/bypass (`FX KILL`). Global Stop flushes all echo, reverb and pre-delay tails cleanly.

### Interface, controls and MIDI

- **Mouse wheel control.** Scroll on knobs and faders (`2%` per notch, `0.2%` with `Shift`). Wheel input is blocked behind modals, armed `RESET LIBRARY` and MIDI Learn, and Mic HPF steps cleanly between `OFF` and `20 Hz`.
- **MIDI Learn and presets.** Every new Mic and Sound System FX Rack control supports MIDI Learn, including momentary Push-to-Talk (`MicPtt`). Sound Presets recall FX Rack and Mic DSP/send parameters while keeping an `OFF` Mic silent and releasing `PTT`.
- **Native Rune scrollbar.** Replaced the `rune-kit` scrollbar with Rune’s native scrollbar and removed the `rune-kit` dependency.
- **Cleaner modals, popovers and closing.** Only one modal and one popover can stay open at a time. `RESET LIBRARY` disarms whenever the menu closes (including with `F11`). `Alt+F4` and the window close buttons now open the exit prompt on top of open Smart Crate or tag editors, keeping your text if you cancel.

### Control from outside the app (`slktr-cli` and `slktr-mcp`)

- **Mic and FX parity.** Added `mic.status`, `mic.set`, `fx.status` and `fx.set` JSON-RPC IPC methods, `slktr-cli mic status|set` and `slktr-cli fx status|set` commands, and `slktr_mic_status`, `slktr_mic_set`, `slktr_fx_status` and `slktr_fx_set` MCP tools. `app.status`, `slktr-cli status` and `slktr://status` now include `mic` and `fx` summaries.
- **Direct decode failure reporting.** `slktr_deck_load` (`deck.load`) now waits for decode completion and returns decode errors directly (and exposes `load_error` on deck status) while leaving the previous track intact.
- **Deterministic shutdown status.** Closing SLKTR returns `APP_CLOSING` (`not_running`), so `slktr://status` reports `{"running": false}` cleanly during shutdown instead of an error.

### Stability and release packaging

- **Momentary hold tracking.** Punches, momentary kills, pitch nudge, Dub Siren and Mic `PTT` share one hold table so controls never stick on focus loss, modals, modifier changes, MIDI Learn toggles, MIDI unplugs, Global Stop or preset recall. Siren `LATCH` behaves the same across keyboard, MIDI and UI.
- **Deck, backspin and sampler loads.** Deck loads now track a single state so failed or refused loads keep the loaded track, `STOP`/pause during load cancels autoplay and `NEXT` never confuses target loads. Pressing `PLAY` before a backspin starts no longer blocks future backspins, and failed pad loads no longer wipe newer loads on the same pad.
- **Independent LIVE streams and AutoDJ phase.** Changing one LIVE deck’s input or rescanning devices leaves other active streams untouched; an `OFF` input stays silent on preset recall and `FILE → LIVE → FILE` stays paused. AutoDJ now derives its phase directly from active jobs and reports cleanup as its own phase.
- **Library save recovery.** Background library saving retries with backoff if the save worker dies and records any final exit save failure in `library-save-failed.txt` for the next start.
- **User guides.** Added guides for getting started, signal flow and FX, controls and MIDI, and the CLI and MCP tools under `docs/`.
- **Verification and packages.** Added repository invariant tests (`repo_invariants.rs`) and `scripts/verify.ps1`. Unified release archive names (`SLKTR-<version>-windows-x64.zip`, `-macos-arm64.zip`, `-linux-x64.tar.gz`) with one verified `SHA256SUMS.txt` and removed outdated testing notes from the README.

## 0.1.8 - 2026-12-23

### Before you upgrade

- **The library has a new format, so your folders need adding again.** SLKTR now keeps its library in `library.db`. An older `crate.json` library is not imported: add your folders again after updating. The old file is left untouched.

### Decks

- **Instant Double.** Copy one deck’s track, position and play state onto the other with the two-disc button, `Alt+Right` (A to B) or `Alt+Left` (B to A).
- **Beat Jump.** Jump 4, 8 or 16 beats from the arrows beside each deck, or with `Ctrl`/`Cmd` + `←`/`→` (add `Shift` for Deck B).
- **Chained cue and jump accuracy.** Cue and Beat Jump presses in quick succession now add up from where the deck is heading, and the latest press wins.
- **Clearer deck controls.** The deck header and transport adapt to the window width, long titles scroll, and Beat Jump and Auto-Loop share a consistent right-hand column. Active loops are easier to see on the waveform.
- **REC and STOP moved to the bottom bar**, where Stop is now labelled **STOP AUDIO**. The window buttons are no longer cut off.

### Library

- **Smart Crates.** Build rule-based crates from BPM, key, genre, riddim and tags, with a live count of matching tracks.
- **Genre, riddim and tags.** Right-click a track and choose **Edit Tags / Riddim...**. Genre is also read from the file’s own tags.
- **SQLite library.** `library.db` uses write-ahead logging and saves only what changed. While SLKTR is open, copy `library.db`, `library.db-wal` and `library.db-shm` together when backing up.
- Track times are now stored with the library. Silent tracks no longer fail analysis.

### Control from outside the app

- **`slktr-cli`** controls the decks and scans, analyzes, searches and tags the library from a terminal or script. Library commands work with SLKTR closed.
- **`slktr-mcp`** lets an AI assistant do the same through the Model Context Protocol.
- Both use a local connection on your own computer. TCP is off unless you turn it on, with a token for other machines. TCP traffic is not encrypted.
- A second copy of SLKTR now says that the first one keeps the control connection.

### Packages

- The Windows, Linux and macOS downloads include `slktr-cli` and `slktr-mcp`.
- **Linux x64 is now a release download.** It needs Ubuntu 22.04 (glibc 2.35) or newer.
- **The macOS download is no longer marked experimental.**
- Download names now follow one pattern, and one `SHA256SUMS.txt` covers all of them.

## 0.1.7 - 2026-12-22

### AutoDJ, handoff and 1-Deck mixing

- **Unified opposite-deck handoff & shadow deck.** Left-clicking the directional handoff button (`→◉` / `◉←`) or pressing `F3`/`F4` always runs a quantized transition to the opposite deck — one-shot when `AUTO` is off, continuous when `AUTO` is on. `AUTO`, `MIX`, and handoff now work identically in `1 DECK` mode using the hidden shadow deck, keeping the outgoing deck visible with a `"Mixing to …"` progress badge until post-mute cleanup finishes.
- **Automix types & silence trimming.** Added `SMART`, `TRIM INTRO/OUTRO`, `FADE OUT / CUT IN`, and `BACK-TO-BACK` modes plus `TRIM SILENCE (-48 dB)` (default ON) with dimmed waveform skip overlays and `IN`/`OUT` markers when `AUTO` is active.
- **Immediate both-playing pickup & honest handoff states.** Enabling `AUTO` while both decks play resolves the active source deck via crossfader position (breaking center ties with `MASTER`) and schedules immediately. Only the active source deck's handoff button is enabled; it pulses throughout active transitions and cleanup while the standby deck stays dimmed. Dedicated `↻` swap-disc buttons reroll the paused standby or shadow track on left-click.

### Library, drag-and-drop and safeguards

- **Drag-and-drop & smart double-click.** Drag tracks from the library onto Deck A, Deck B, or `QUEUE`, and drag rows inside `QUEUE` to reorder with a live insertion line. Double-clicking a library track loads paused onto an empty or paused non-LIVE deck first. `QUEUE` now opens by default when the Library is active.
- **Unified load & source-switch guards.** Loading onto a playing or active `LIVE` deck, or switching `FILE ↔ LIVE` on a playing/active deck, opens a keyboard-isolated confirmation modal (`Enter`/`Escape`). Added an explicit `ON`/`OFF` power switch beside `MUTE` on `LIVE` decks (switching `LIVE → FILE` while `OFF` skips the modal) and updated inactive LIVE preset pads to match FILE hot-cue anatomy.

### Interface, popovers and performance

- **Split & unified popovers.** Separated `AUTO` (vertical `TYPE` list with descriptions + `TRIM SILENCE`) and `MIX` (`STYLE`, `LENGTH`, `BPM MATCH`) popovers and unified `AUTO`, `MIX`, and `Settings` onto one elevated shell, dropdown surface, and segmented control style.
- **Unified 1-Deck layout & header color system.** Kept the 5-column horizontal FX rack consistent across `1 DECK` and `2 DECK` (both `LIBRARY ON` and `OFF`), unlocked `CONSOLE` toggling in `1 DECK` mode, restored bright skin-matched header accents, and added 3-state crossfader curve color coding (`BLEND` / `CUT` / `LIN`).
- **Performance & audio stability.** Generalized single-deck audio lock to whichever deck is live, finalized macro/gain/curve restoration on manual takeover, moved LIVE waveforms to zero-rebuild `canvas_with_live`, cached AutoDJ visuals/cue bounds/beatgrids, and wrapped `TrackAnalysisCache` in `Arc` for O(1) persistence snapshots.

## 0.1.6 - 2026-12-21

### Decks and mixing

- Switch between Selector and DJ Mode without losing your place in the library. DJ Mode puts both decks above the track list. Show or hide the console, library and sampler independently.
- Zoom into a waveform, jump by beats or loop a phrase. Quantize snaps cues and loop starts to the beat. **Deck looping now defaults to off.**
- Shape each deck with its own filter. Choose Blend, Cut or Linear for the crossfader. Separate left and right clip indicators show which channel peaked.

### AutoDJ and the queue

- Select tracks in the library and choose **Add to Prepare**. The resizable QUEUE panel shows what’s loading and which deck is ready. AUTO plays the queue first, then follows the current library view.
- Choose Blend, Bass Swap, Echo Out, Filter Wash or Quick Cut. Right-click MIX to cycle styles.
- With **AUTO** on and two file decks, press the handoff button to arm a transition. SLKTR uses the beat grid when available. Press again to cancel, or move the crossfader during the mix to take over.
- With **AUTO** off, the handoff button loads the next eligible track on that deck.

### Library and analysis

- Browse folders and crates in one library. Search by track or artist, filter by key or tempo, select ranges and edit crates in place. Older crates migrate when opened.
- Resize the collections sidebar and queue to fit your screen. Scroll through large libraries with a draggable scrollbar. Search indexes and a disk cache for artwork cut down on repeated work.
- Analyze selected tracks in parallel, follow progress in the library and cancel a batch while it runs. Playback takes priority over background analysis.

### Fixes and safeguards

- Removing a folder clears stale entries from the catalog. A failed deck load clears its pending state without overwriting a newer selection.
- The Stop button and Shift+Backspace now ask for confirmation. A MIDI Global Stop still stops audio immediately.

## 0.1.5 - 2026-12-16

- **Live input audio overhaul.** Rebuilt the live-input capture pipeline with a 25 ms jitter-buffer
  prefill, drift-compensated fractional resampling (±0.5% bounded fill servo), click-free 4 ms
  underrun fade/recovery, backlog trimming, stereo extraction from multichannel virtual buses
  (such as Voicemeeter and VB-Audio Cable), and a 5 ms ramped warm `MUTE` that keeps the capture
  stream alive for instant unmuting.
- **Redesigned LIVE deck console.** Added a dedicated LIVE strip with device selector, `OK`/`DROPS`
  health badge (click to reset counters/clip), `MUTE` toggle, stacked stereo L/R meters with
  latched `CLIP` indicator, stream format and buffer readout, `GAIN`/`HPF`/`WIDTH`/`BUF` knobs
  with flat `RESET`, and four skin-matched LIVE preset pads with `SAVE` overwrite. File-only deck
  controls dim and disable cleanly in LIVE mode.
- **Waveform clarity and skin-matched hot-cue colors.** Switched waveform beat/bar overlays to
  short edge-anchored ticks with lower opacity and earlier density thinning so the waveform,
  playhead and cue flags stay dominant. Added distinct skin-matched default hot-cue colors for
  slots 1–4 while preserving imported Serato and Rekordbox cue colors.
- **FX-only Sound Presets.** Loading a Sound Preset now updates only FX modules and Master Inserts
  (Tape Echo, Reverb, Dub Filter, Dub Siren, Colour Filter, Bus Glue and their sends/switches),
  leaving isolators, deck source, transport, cues, loops, pitch/sync/key-lock, crossfader, master
  gain, limiter and headphone monitoring untouched.
- **Global Stop / Panic and in-app exit modal.** Added a header `PANIC` control (`Shift+Backspace`,
  MIDI action `global_stop`) that pauses both decks, stops all sampler voices and cue audition,
  mutes active LIVE inputs, releases FX holds and siren latch, and clears echo/reverb tails.
  Replaced the native OS close dialog with an in-app `EXIT SLKTR?` modal that lists active audio
  or recording and supports `Esc`/`Enter`.
- **Engine, UI and library performance.** Added slice-based PCM processing and output rendering,
  moved retired PCM cleanup outside the consumer lock, shortened recording/output lock scopes,
  bounded MIDI/sample/analysis UI drain batches, reused live text buffers, reduced allocations
  during folder scans/sorting, and streamed JSON library saves.

## 0.1.4 - 2026-12-14

- **Virtual crates and imports.** Import Rekordbox XML libraries, Serato `.crate` files and
  M3U/M3U8 playlists alongside folder crates. Imported playlists keep their tree, support
  Previous/Next and auto-next, flag missing files, and can be relinked from a chosen folder.
- **Background analysis and metadata.** Read embedded tags and analyze missing BPM, key and beat
  grids in the background, cached once per file fingerprint and shared across both decks.
  Choose Standard, Camelot or Open Key notation and apply per-track `x0.5`, `x1` or `x2` BPM
  overrides. Added bounded bulk `ANALYZE`/`CANCEL` with `QUEUED`/`ANALYZING` progress and
  analysis-cache pruning/cleanup.
- **Master Clock, Sync, Key-Lock and Tape Echo CLK.** Elect either deck as master clock,
  tempo/phase-sync the other deck, lock pitch while changing tempo with key-lock, and lock Tape
  Echo repeats to the master clock with `CLK` (enabling `CLK` automatically enables tempo sync).
- **Hot cues, beat-grid editing and waveform overlays.** Four color-coded hot cues per deck with
  optional imported labels, learnable as MIDI actions, plus `SET 1` downbeat placement and
  ±10 ms grid nudge. Waveforms now draw beat-grid ticks, downbeat markers, hot-cue flags and a
  live beat-phase/downbeat/phase-lock indicator.
- **Harmonic crate search and tempo filtering.** Search local and virtual crates by title,
  artist, filename, folder or playlist; filter by harmonic key compatibility or a ±6% BPM window
  around 1×, ½× and 2× tempo; sort by BPM ascending/descending or Camelot key; and highlight
  exact, relative and adjacent key matches against the master deck. Typing in the search field
  no longer triggers deck or sampler shortcuts.
- **Interactive relinking.** Added `RELINK` with missing-track counts to resolve moved files in
  imported virtual crates in place, preserving crate/playlist order, IDs and manual edits.
- **MIDI profiles.** Removed the bundled Numark Party Mix starter profile. Existing saved
  mappings still load, and MIDI Learn remains available for custom bindings.
- **Distribution.** Added experimental Apple Silicon packaging and separated the website
  from the app build. The offline Sound Crate builder accepts a custom sampler template.

## 0.1.3 - 2026-12-12

- Expanded the sampler to 16 pads across two rows with bundled preset banks, loop modes, start
  offsets, and two-row keyboard/MIDI/drop routing.
- Redesigned the Sampler Editor with a centered Pad Inspector, a single `EDIT PAD` mode toggle
  (removing per-pad `EDIT` pills so pads stay dedicated performance triggers with outline hit
  highlights), DJ headphone-only `CUE` pad audition, header `DIRECT / THRU KILLS` routing and
  `STOP ALL` controls, a droppable waveform with live playhead, and subtle `Q..I` / `⇧Q..⇧I`
  keycap hints.
- Eliminated audio-thread mutex contention on output cue routing and live input capture, retired
  full `Arc<Track>` and `Arc<SampleBank>` handles off the render thread, and added NaN/Inf
  sanitization and denormal flushing across IIR/SVF/reverb loops.
- Upgraded `LookaheadLimiter` to an O(1) monotonic peak window with smooth lookahead attack,
  smoothed colour filter and aux return parameters, cached reverb/echo tone cutoffs, and upgraded
  deck varispeed playback to 4-point cubic Hermite interpolation.
- Reduced idle UI CPU usage (30 Hz wakeup cadence + cached time/GR readouts), made config and
  crate JSON writes atomic, fixed MIDI Learn palette colours in warm skins, added `.aac` to the
  sample picker, and wired a vinyl backspin Easter egg onto each deck's spinning disc icon.
- Added `NEW | LOAD | SAVE | RESET` preset controls for both Sound Presets and Sample Player
  kits (create a named blank kit/preset, load from file, save as, or reset to defaults).
- MIDI Learn now dispatches incoming hardware controls live while Learn mode is active so you can
  see and test mapped knobs, faders, and buttons immediately before exiting Learn, filters paired
  14-bit CC LSB messages so DJ controllers never mis-learn wrapping LSB CCs, and maps physical
  centre detent (`CC 64`) to exact centre on bipolar controls.
- Swapped `DUB FILTER` and `AUX PUNCH` in the 1-Deck layout so `AUX PUNCH` gets the full-width
  bottom strip for all six send/filter knobs and both `PUNCH` buttons.
- Tuned `[profile.dev]` dependency optimization and wired Rune `App::dev_state` for faster
  `rune dev` iteration.

## 0.1.2 - 2026-12-12

- MIDI Learn keeps the selected control highlighted until it is remapped or the user clicks
  away, with a persistent WAITING / MAPPED footer readout instead of a transient status line.
- MIDI mappings in schema 2 remember the incoming channel, so controls that share a CC or note
  number on different channels (such as the Numark Party Mix) no longer overwrite each other.
  Schema 1 profiles still load and match every channel.
- Added a Numark Party Mix starter mapping under `mappings/`.
- Refreshed the README screenshot and removed archived layout and exploration images.

## 0.1.1 — 2026-12-12

- Windows release builds now open SLKTR without a separate terminal window.
- Updated both console layouts with centred CLIP indicators, matched KILL/HOLD
  buttons, clearer meters and empty waveform hints, and a wider dual-deck crossfader.
- Added a persistent sampler toggle and a temporary drawer for short windows down to 1360 × 720.
- Added elapsed recording time, a limit countdown, and separate SAVE and discard controls.
- Improved output recovery and moved retired audio buffer cleanup off the audio thread.

## 0.1.0 — 2026-12-11

Initial SLKTR release: a native, MIT-licensed dub station built in Rust with Rune and a custom
Rust DSP engine.

### Console and decks

- **1-Deck preamp** and **2-Deck DJ console** layouts, toggleable from the header and persisted
  with the active skin in `settings.json`; 1-Deck mode smoothly forces the hidden crossfader to full
  Deck A.
- Two independent decks A and B with separate tracks, background loading, play/pause, seek,
  full-track loop, A/B loop markers, cue markers, dB gain and ±12% varispeed.
- Interactive 384-bucket deck waveforms rendered as 128 hardware columns, with played shading, a
  live playhead, cue and A/B loop markers, and click/drag seeking across the full track.
- Deck A starts with the generated demo riddim; Deck B starts empty.
- Momentary pitch nudge at ±3.5% on top of varispeed, smoothed in and out per sample.
- Blend/Cut crossfader with per-sample gain smoothing, a double-click centre reset and 1.5 s
  auto-crossfade A/B buttons.
- Vinyl backspin / pull-up on `P` / `Shift`+`P` (MIDI Notes 41/42), with a fixed
  brake–reverse–coast envelope, cue-point landing and PLAY cancel.

### Isolator, effects and master

- Independent per-deck four-way LR4 isolators, band gains, latching **KILL** and momentary
  **HOLD** buttons and 8 band meters, with Deck A and Deck B cutting and boosting independently.
- Post-isolator per-deck echo/reverb sends, crossfader applied to each deck’s isolator output, and
  a `SINGLE_DECK_MODE` override for the 1-deck layout.
- **Option 2 Master**: deck FX/send flanks, tall segmented stereo meters above the MASTER dial, a
  shared VERB A / MASTER / VERB B control row in 2-Deck, a bordered master-inserts tray, a headphone
  cue tray, the master-bus limiter anchor, and the hardware crossfader on one vertical axis in
  2-Deck mode.
- **Colour Filter** master insert: bipolar sweep from a resonant low-pass at 80 Hz through an exact
  neutral centre to a resonant high-pass at 4 kHz, with resonance and a click-free wet ramp.
- **Bus Glue** master insert: stereo-linked 4:1 peak compressor with threshold and parallel mix,
  placed on the full mix after the per-deck FX bypass; the master limiter still follows.
- **`DECK_A_FX_ENABLED` / `DECK_B_FX_ENABLED`** split each deck’s universal FX path. FX OFF keeps
  deck level, isolator, kills, crossfader and cue; it removes that deck’s sends and punch taps and
  rejoins through a clean dry bypass while echo/reverb tails ring out naturally.
- **Per-deck FX HOLD paddles** in the master bridge. HOLD XORs the stored FX switch: FX OFF + HOLD
  punches that deck wet into Echo, Reverb, Dub Filter and Colour Filter; FX ON + HOLD punches the
  clean dry bypass. Release closes the deck’s send input while echo/reverb tails ring out.
  `fx_hold_active` is runtime-only — no `ParamId`, `ParamId::COUNT` stays 149 and preset schema v1
  is unchanged.
- FX HOLD is a pair of MIDI **actions**, not parameters. Deck A/B FX HOLD bind as momentary actions
  (Note On/Off or CC ≥64/<64), persist in mapping profiles and do not appear in preset JSON.
- Tape echo with time, feedback, tone, wow/flutter modulation and return, plus tap tempo and
  tempo-synced 1/4, dotted 1/8 and 1/8 repeats.
- Selectable reverb: a dispersive spring tank with decay/tone, or a Freeverb-style room.
- Resonant dub filter with low-pass, high-pass and band-pass modes, smoothed cutoff/resonance and
  music-only/master routing. Echo and reverb returns survive kills and, by default, filter sweeps.
- Dub Siren with 14 presets, sine/square/sawtooth/triangle carriers and five LFO shapes (Sine,
  Square, Ramp Down, Ramp Up, Chopper) over an exponential ±1.5-octave sweep, a momentary
  de-clicked FIRE gate, optional latch, dry level and echo/reverb sends. Live LFO shape changes
  glide rather than step; every trigger still resets phase to the top of the cycle.
- ON/OFF on every effects rack module preserves the controls’ settings. Tape Echo and Reverb fade
  out their returns and stop taking input; Aux Punch bypasses its punch buttons and global send
  trims while leaving individual sends active.
- Master L/R, gain reduction, isolator band and aux-return meters use three-zone segmented LED
  ladders with held peaks; live metering repaints at the poll rate without rebuilding the view.
- Master bus with the inserts, dB gain, a 3 ms lookahead brickwall limiter at −0.3 dBFS,
  independent L/R peak and RMS segmented meters, gain-reduction readout and a held clip indicator.
- Master-bus recording to 32-bit float WAV (up to three minutes).

### Sources, samples and I/O

- Load and play **WAV, MP3, FLAC, M4A/AAC, Ogg, Opus and AIFF** files, decoded on a background
  worker with a visible loading state.
- Fast decode and async loading: a 48 kHz zero-interpolation path, fixed-point resampling for other
  rates, one output allocation, a fused 384-bucket overview pass and a single publish per load.
- Per-deck **FILE / LIVE** source selection with independent capture streams, same-device fan-out,
  UR/OR counters and separate capture devices; a LIVE deck feeds the same gain, isolator, sends,
  cue and crossfader strip as a file deck.
- Named master output with hot-swap between System Default and a real interface; switching output
  keeps parameters, FX and playheads intact and falls back to System Default with a footer note.
- Source bus with independent dB deck gains, per-deck isolators, crossfader law and cue taps. FILE
  and LIVE sources feed the same pre-isolator deck strip.
- Headphone cue bus with per-deck cue toggles, CUE MIX, split-mono monitoring and a dedicated
  `PHONES_LEVEL` trim.
- Header **PHONES OUT** selector with **Off / Split**, **Main Ch 3/4** and any second OS output
  device. Main Ch 3/4 opens one four-channel stream (master on 1/2, stereo cue on 3/4); a separate
  device drains a pre-allocated lock-free cue ring with a resampling, drift-compensated receiver.
  Dedicated routing always keeps Main OUT on clean stereo master, falls back to Off/Split without
  interrupting it if the phone endpoint is lost, and persists the selection in `settings.json`.
  `SCAN` refreshes both endpoint lists.
- **8-pad polyphonic sample player** with targeted per-pad load/clear, per-pad gain and
  echo/reverb sends, click-free retrigger/steal and a `DIRECT` / `THRU KILLS` isolator-routing
  switch.

### Presets, crate and control

- **37 factory presets**: 5 global recalls (Default, Heavy Dub, Siren / FX Ready, Sound System,
  Steppers / Club) plus 14 Dub Siren, 6 Tape Echo, 6 Reverb and 6 Dub Filter module presets.
  Module presets write only their own `ParamId` set, and turning a knob marks the active module
  preset as edited until the next recall.
- Folder-tree DJ crate browser: Deck A and Deck B each keep an independent crate — folder tree,
  expanded folders, recursive counts, selection, loaded row and Auto-Next state. Add folders or
  files, scan large directories off the UI thread, persist both crates in a schema-v2 `crate.json`,
  navigate with wrapping Prev/Next, and load with double-click or Enter.
- Empty and non-audio folders are pruned from the tree, and dropping one reports a clear footer
  status instead of adding a dead `0 TRK` root.
- OS drag-and-drop for decks, the crate drawer and sample pads, with target hover highlighting,
  folder scanning, unsupported-file status text and explicit one-file-per-pad handling.
- Built-in 8-fader + master MIDI map: faders 1–4 Deck A bands, faders 5–8 Deck B bands, fader 9
  master, plus crossfader, deck sends, effect knobs, kills, sample pads and transport.
- MIDI learn and mapping profiles: absolute/relative CC, momentary/toggle Notes, built-in and user
  JSON profiles, auto-save and export/import.
- Ten master, deck-FX, phones and siren parameters at indices 139–148 — Colour Filter
  enable/sweep/resonance, Bus Glue enable/threshold/mix, Deck A/B FX enable, phones level and siren
  LFO shape — persisted by stable key and available to MIDI Learn.
- Four matte hardware skins: Matte charcoal, Pitch Black / Rasta sound-system LEDs, warm Vintage
  Preamp, and aged Vintage Rasta (ROOTS), with sharp 1-2 px silkscreen geometry and recessed wells.
  The SKIN dropdown pairs each skin name with five compact palette swatches (faceplate background
  plus four LED accents); the closed control shows only the active palette.
- Keyboard control for transport, kills, HOLD, echo/reverb punch, tap tempo, siren, loops, cue
  set/jump, nudge, backspin, layout, skins, recording, sample pads, seeking and the crate.
- Stable contracts: `ParamId` values `0..=148` (`ParamId::COUNT` is 149), preset schema v1 and
  crate schema v2.
- Headless `--snap` snapshots plus unit, DSP-harness and verification tests, and a Windows CI
  workflow.

### Packaging

- Added `scripts/package-release.ps1`, a repeatable Windows x64 portable release builder. It reads
  the version from `Cargo.toml`, builds with `--locked` (unless `-SkipBuild`), verifies the
  executable’s `ProductName = SLKTR` and `ProductVersion = 0.1.0` metadata, stages
  `dist/SLKTR-0.1.0-win-x64/` with the binary, `README.md`, `CHANGELOG.md` and `LICENSE`, runs an
  isolated `--snap` smoke test with an empty `APPDATA`, and writes
  `dist/SLKTR-0.1.0-win-x64.zip` plus a lowercase `dist/SHA256SUMS.txt`.
- Release verification: `cargo fmt --all -- --check`, `cargo clippy --all-targets --locked --
  -D warnings`, `cargo test --locked` (**251 passed, 0 failed, 3 ignored**) and the portable
  packaging smoke test.

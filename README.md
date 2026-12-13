# SLKTR

An open-source, native dub station for playing finished tracks through a sound-system-style
preamp. Built in Rust with [Rune](https://github.com/anomalyco/rune).

![SLKTR](docs/screenshots/slktr.png)

**Status: 0.1.2 — a 1-deck preamp and 2-deck DJ console with the Option 2 master,
per-deck FX, 37 presets, a folder-tree crate browser and OS drag-and-drop.** SLKTR is not a
finished Amp FreQQ replacement. It is a clean-room exploration of the same idea: one or two decks
into a sound-system preamp with independent per-deck isolators, per-deck FX sends, a tape echo,
spring and room reverbs, a resonant filter, a master Colour Filter and Bus Glue, a five-shape Dub
Siren and a sampler, all playable from one window. The name comes from the selector at a sound
system — the person who picks and plays the records.

Amp FreQQ is a commercial product by Slawter Studios Ltd. SLKTR is independent and is not
affiliated with or endorsed by them. See [Independence and naming](#independence-and-naming).

## Why

Amp FreQQ established the shape of a modern dub station: an isolator first, effects second, and
hands-on control above everything. It is closed-source, paid, and Mac/Windows only. SLKTR
takes the same musical workflow as a starting point and asks what an MIT-licensed, community-owned
instrument could become:

- **Free and open source.** Read the DSP, change the crossover points, add a controller mapping,
  ship a skin.
- **Native Rust, no Electron.** The UI is GPU-rendered by Rune; the audio engine is a plain
  `rune-media` render callback with no per-sample allocation.
- **A real rack, not a DAW.** Four bands, two sends each, one effects rack. No plugin host, no
  project files, no subscription.
- **Built to be extended.** MIDI learn and profiles, sound presets and a clean `ParamStore` are in
  the box; stem mode, a controller library and deeper audio routing are the next layers.

## What works today

- **Two independent decks, A and B**, each with background loading, play/pause, seek, full-track
  loop, A/B loop points, cue marker, position display, dB gain, ±12% varispeed and a vinyl
  backspin / pull-up. Deck A starts with the generated demo; Deck B starts empty.
- **Interactive deck waveforms** built from a 384-bucket peak overview (128 hardware columns),
  with played shading, a live playhead, cue and A/B loop markers, and click/drag seeking.
- **Blend/Cut crossfader** from full Deck A to full Deck B, with per-sample gain smoothing, a
  double-click centre reset and 1.5 s **auto-crossfade** A/B buttons.
- **Momentary pitch nudge** at ±3.5% on top of varispeed, with a smooth return to the base pitch on
  release.
- **Dedicated PHONES OUT selector** beside the master OUT: **Off / Split** keeps the historical
  single-stream cue monitor; **Main Ch 3/4** opens a four-channel main stream and sends clean
  stereo master to 1/2 and stereo cue to 3/4 on one clock; any second OS output can carry the cue
  through a pre-allocated, drift-compensated stereo ring. While a dedicated route is active the
  main output stays clean stereo master regardless of CUE SPLIT. Per-deck cue toggles, CUE MIX,
  a dedicated PHONES trim and a protective ceiling shape the cue.
- Load and play **WAV, MP3, FLAC, M4A/AAC, Ogg, Opus and AIFF** files, decoded on a background
  worker with a visible loading state.
- **Varispeed deck pitch** at ±12%, with linear fractional-frame interpolation.
- **Cue point** and optional **A/B loop** points alongside the full-track loop.
- A generated **demo riddim** so the instrument is playable before loading anything.
- **Independent four-way, phase-coherent Linkwitz-Riley 24 dB/oct isolators** for Deck A and
  Deck B (sub, bass, mids, tops) at 90 Hz / 300 Hz / 3 kHz, each with per-band dB gain from −∞ to
  +12 dB, latching **KILL** and momentary **HOLD** buttons, and its own segmented LED band meters.
- **Per-deck post-isolator echo and reverb sends**, plus global sends and momentary **punch-in
  bandpasses** that grab a pre-kill frequency slice from the music sum.
- **Tape echo** with time, feedback, tone, wow/flutter modulation and return, plus tap tempo and
  tempo-synced 1/4, dotted 1/8 and 1/8 repeats.
- **Selectable reverb:** a dispersive spring tank with decay/tone, or the Freeverb-style room.
- **Resonant dub filter** with low-pass, high-pass and band-pass modes, smoothed cutoff/resonance
  and music-only/master routing. Echo and reverb returns survive kills and, by default, filter
  sweeps.
- **Dub Siren** with 20 presets, sine/square/sawtooth/triangle/reed carriers and six LFO shapes (Sine,
  Square, Ramp Down, Ramp Up, Chopper, Clash) over an exponential ±1.5-octave sweep, a momentary
  de-clicked FIRE gate, optional latch, dry level and echo/reverb sends. Live LFO shape changes
  glide rather than step; every trigger still resets phase to the top of the cycle.
- **Option 2 Master:** deck FX/send flanks and tall segmented meters above a shared
  VERB A / MASTER / VERB B row in 2-Deck (VERB A / MASTER in 1-Deck), a bordered master-inserts
  tray and a headphone cue tray. The tray holds the bipolar **Colour Filter** (resonant LP at
  80 Hz through exact neutral centre to resonant HP at 4 kHz) and **Bus Glue** (stereo-linked 4:1
  peak compressor with threshold/mix). Legacy **Dub Drive and Tremolo** slots remain in preset
  files but are inert and have no console controls.
- **Per-deck FX enable** (`DECK_A_FX_ENABLED` / `DECK_B_FX_ENABLED`). FX OFF keeps the deck
  audible through its level, isolator, kills, crossfader and cue, removes that deck’s sends and
  punch taps, and rejoins through a clean dry bypass while echo/reverb tails ring out.
- **Per-deck FX HOLD paddles** sit centred in the FX→ECHO gap in the master bridge, with the
  `[FX]` button on the same paddle/ECHO axis. HOLD XORs the stored FX state: FX OFF + HOLD punches
  that deck wet into Echo, Reverb, Dub Filter and Colour Filter; FX ON + HOLD punches the clean dry
  bypass. Release closes the deck’s send input while the echo/reverb tails ring out. The paddle is
  runtime-only (`fx_hold_active`), not a parameter or preset value; its cap drops 1–2 px and shows
  the deck accent for a wet punch or neutral ink for a dry punch.
- **ON/OFF on every effects rack module** preserves the controls' settings. Tape Echo and
  Reverb fade out their returns and stop taking input; Aux Punch bypasses its punch buttons
  and global send trims while leaving individual sends active.
- **Segmented LED ladders** for master L/R, gain reduction, isolator bands and echo/reverb returns,
  with green/amber/red zones and held peak caps. Meters repaint continuously while the app runs.
- **16-pad polyphonic sample player** with six selectable sample presets, per-pad load/clear, gain and
  echo/reverb sends, click-free retrigger/steal and a `DIRECT` / `THRU KILLS` isolator-routing
  switch.
- **Per-deck FILE / LIVE source** through a lock-free SPSC ring: each deck can play its loaded
  track or that deck’s capture input, with its own device, underrun/overrun counters and
  sample-rate conversion. Two decks on the same endpoint share one capture stream.
- **Named master output** with hot-swap between System Default and a real interface. Switching
  keeps parameters, FX and playheads; a failed device falls back to System Default with a footer
  note.
- **Source bus** with independent dB deck gains, per-deck isolators, crossfader law and cue taps.
  FILE and LIVE sources feed the same pre-isolator deck strip.
- **Master-bus recording** to 32-bit float WAV (up to three minutes).
- **Master bus** with the inserts, dB gain, a 3 ms lookahead brickwall limiter at −0.3 dBFS,
  independent L/R peak and RMS segmented meters, gain-reduction readout and a held clip indicator.
- **Built-in 8-fader + master map**: faders 1–4 Deck A bands, faders 5–8 Deck B bands, fader 9
  master, plus crossfader, deck sends, effect knobs, kills, sample pads and transport. Any
  controller that sends the same CCs works.
- **Toggleable 1-deck preamp and 2-deck DJ layouts**, persisted with the active skin in
  `settings.json`. The 1-deck layout hides Deck B and forces the hidden crossfader to full Deck A.
- **Four matte hardware skins**, selected from the SKIN dropdown: each entry pairs a five-colour
  palette preview (faceplate background plus four LED accents) with its name, while the closed
  control shows only the active palette. Skins are Matte charcoal, Pitch Black / Rasta
  sound-system LEDs, warm Vintage Preamp, and aged Vintage Rasta (ROOTS), with sharp 1-2 px
  silkscreen geometry and recessed wells.
- **MIDI learn and mapping profiles**: click **MIDI LEARN**, click a control, then send a CC or
  Note. Absolute/relative CC, momentary/toggle Notes, built-in and user JSON profiles. All ten
  master, deck-FX, phones and siren controls below are learnable and persisted by stable key.
- **Sound presets**: five factory recalls — Default, Heavy Dub, Siren / FX Ready, Sound System and
  Steppers / Club — plus Save/Load in the user config directory and Export/Import through file
  dialogs.
- **Per-module effect presets**: 20 Dub Siren, 6 Tape Echo, 6 Reverb and 6 Dub Filter presets
  recalled from each panel header without touching the rest of the rack (37 presets in total with
  the five global recalls).
- **Folder-tree DJ crate browser**: Deck A and Deck B each keep an independent crate — folder tree,
  expanded folders, recursive counts, selection, loaded row and Auto-Next state. Add folders or
  files, scan large directories off the UI thread, persist both crates in a schema-v2 `crate.json`,
  navigate with wrapping Prev/Next, and load with double-click or Enter. Auto-Next advances the
  deck's own crate when its loop is off.
- **OS drag-and-drop** onto either deck, the open crate drawer or a sample pad, including folder
  drops that queue a recursive scan. Empty and non-audio folders are pruned, and unsupported or
  empty drops surface a footer message instead of adding an empty root.
- **Keyboard control**: Space Deck A play/pause, `K` Deck B play/pause, `1`–`4` Deck A latch
  kills, `5`–`8` Deck B latch kills, `Z`/`X`/`C`/`V` and Shift+`Z`/`X`/`C`/`V` momentary HOLD kills,
  `D`/`F` echo/reverb punch, `B` tap tempo, hold `S` for the siren, `L`/`O` deck loops, `A`/`G`
  and `H`/`J` deck cue set/jump, `[`/`]` and `-`/`=` momentary nudge, `P` / `Shift`+`P` backspin,
  `\` toggles 1/2-deck layout, `/` cycles skins, `M` record, `Q W E R T Y U I` pads 1–8 (Shift for 9–16), arrows
  seek Deck A and Shift+arrows Deck B; `Tab` opens the crate, `Up`/`Down` navigate and `Enter`
  loads.
- Headless screenshots and tests (`--snap`), so UI changes can be checked without a display.

## Quickstart

1. Launch SLKTR. The demo riddim loads on Deck A; Deck B starts empty. Press `\` or use the
   header toggle for the 1-deck preamp layout; `/` cycles Matte, Rasta, Preamp and ROOTS.
2. Press `Space` or **PLAY** on Deck A, then cut the four bands with `1`–`4` or hold `Z`–`V`
   (Deck B: `5`–`8`, or Shift+`Z`–`V` for momentary **HOLD** kills). Use `P` / `Shift`+`P` for
   backspin.
3. Load a track with **LOAD** in either deck panel, or press `Tab` to open the **CRATE** and add a
   folder or files. Drag audio or a folder straight onto a deck, the crate drawer or a sample pad.
   Expand folders with the chevrons; use the centre crossfader, `CUE SPLIT`, `CUE MIX` and
   **PHONES** to monitor both decks, or pick a dedicated **PHONES OUT** route in the header.
4. Throw a hit into the echo with `D` (or the aux **PUNCH** button), and tap tempo with `B`. Open
   the master **COLOR** or **GLUE** insert, or cycle the Dub Siren’s LFO shape, for the master and
   siren controls. Hold a deck’s **FX HOLD** paddle for a wet punch or a clean dry
   punch, depending on that deck’s stored FX switch.
5. Click **MIDI LEARN** for mapping, or use the **PRESET** dropdown in the top utility bar for the
   five factory sound presets. Try the `<` / `>` preset chips in the effect headers for the 32
   module presets.

Keyboard shortcuts are summarised under **What works today**. MIDI learn, mapping profiles, sound
presets and the crate files are described in the sections below.

## Build and run

Rust **1.99.1** is pinned in `rust-toolchain.toml`. A released source tree builds with:

```sh
cargo build --release --locked
```

The binary is `target/release/slktr.exe` on Windows and `target/release/slktr` on macOS and
Linux. Run it directly, or:

```sh
cargo run --release --locked
cargo run --release --locked -- --autoplay
```

### Windows

Install Rust, the **MSVC** C++ build tools, and a recent Windows SDK (the resource compiler embeds
the application icon and version metadata). Visual Studio Build Tools with the "Desktop development
with C++" workload is sufficient. SLKTR is currently QA'd on Windows 11.

### Portable Windows package

`scripts/package-release.ps1` builds a self-contained portable zip for Windows x64:

```powershell
.\scripts\package-release.ps1
```

The script reads the version from `Cargo.toml`, runs `cargo build --release --locked`, checks the
executable’s `ProductName` and `ProductVersion` metadata, stages the binary, documentation,
one combined `LICENSE` and six sample presets in a temporary folder, then runs a headless
`--snap` smoke test from the staged folder with an empty `APPDATA` to prove the package has no
hidden dependency on the repository root. It writes `dist/SLKTR-<version>-win-x64.zip` and
`dist/SHA256SUMS.txt`. Pass `-SkipBuild` to reuse an existing release binary.

### macOS

Install the Xcode command-line tools:

```sh
xcode-select --install
```

Then build with `cargo build --release --locked`. The current source tree has not received the same
runtime audio/MIDI QA pass as Windows; please report device-specific issues.

### Linux

Install ALSA and the Rune runtime libraries. On Debian/Ubuntu:

```sh
sudo apt install libasound2-dev libxkbcommon0 libwayland-client0 libvulkan1 mesa-vulkan-drivers
```

Then build with `cargo build --release --locked`. Wayland and X11 are both supported by Rune; the
current source tree has not received the same runtime audio/MIDI QA pass as Windows.

### Development

```sh
rune dev          # live UI edits where Rune can hot-patch
cargo test --locked
cargo run -- --snap target/slktr.png --size 1600x960 --scale 1
```

The first build is large because Rune pulls its GPU, text and media stack. A debug build is fine
for development, but the demo loop takes noticeably longer to generate. If the audio device cannot
be opened, the UI starts with a silent output so controls and headless tooling remain usable.

## Signal path

```
Deck A/B source (FILE or LIVE) ─► deck gain ─► 4-way LR4 isolator ─► band gain/kill
    ├─ per-deck cue tap (post-isolator, pre-crossfader, pre-FX gate)
    ├─ FX ON  ─► dry + post-isolator echo/reverb sends ─► crossfader ─► music sum
    └─ FX OFF ─► clean dry bypass (deck stays audible; sends and punch taps are removed)

music sum + punch taps + siren dry + sample pads
    ─► dub filter (music-only or master) ─► Colour Filter (processed path only)
    ─► sum with the FX-OFF clean bypass
    ─► Bus Glue ─► master gain ─► limiter
    ─┬─► recorder (stereo master)
     └─► stereo or split-mono monitor (L master, R cue/master blend)

per-deck sends ─► tape echo / spring-room returns ─► back into the music/master sum
```

The engine reads parameters from atomics once per render block. The decoded deck tracks and sample
bank are swapped with `arc-swap`, so loading a file never locks the audio callback. The callback takes
one uncontended mutex around the DSP state (Rune's `on_render` callback is an `Fn`) and a
`try_lock` for the recording tap; there is no per-sample heap allocation.

## MIDI

The default map is an 8-fader + master layout: faders 1–4 are Deck A bands, 5–8 are Deck B bands
and fader 9 is master, with crossfader, deck sends and effect controls on the knobs. The status
line in the footer shows the connected port; **RESCAN** drops and reopens the connection.

**MIDI LEARN** in the top utility bar arms MIDI learn. Click a control, then move a controller or
send a Note On; the next message is bound to that parameter or momentary action. Backspace/Delete
or the learn bar’s **CLEAR** removes the armed target’s bindings. Mappings auto-save to the platform config directory
(`SLKTR/mapping.json` on Windows, `slktr/mapping.json` under the XDG config directory on
Linux, and `Application Support/SLKTR/mapping.json` on macOS). The learn bar also exposes
built-in reset, save/load and JSON export/import. While Learn is on, the selected control stays
highlighted and the footer shows **WAITING** until a CC or Note On arrives, then **MAPPED** with
its channel and message number. Click the control again to remap it, or click away to clear the
selection.

Learned bindings include the MIDI channel (1–16) in mapping schema 2. Older profiles still
load; entries without a channel match every channel. Relearn both sides of a dual-deck
controller if an older mapping combined them.

For the original **Numark Party Mix**, import [this starter profile](mappings/numark-party-mix.json)
using **MIDI LEARN → IMP**. Export your current profile first. Play, cue, headphone cue,
pitch, volume and treble are separate per deck. Bass knobs control each deck’s echo send.
The pads trigger samples 1–4 and 5–8; pressing Browse toggles the crate. Master, crossfader,
phones and cue mix use channel 16. Jog, browse rotation, load, gain trim, sync and pad modes
are unassigned. MIDI addresses follow the [Mixxx Party Mix mapping](https://github.com/mixxxdj/mixxx/blob/main/res/controllers/Numark-Party-Mix.midi.xml).

### 0.1.0 controls

The ten parameters introduced in 0.1.0 are ordinary automatable controls and can be learned, saved
in a mapping profile and exported/imported like any other binding:

| Index | Key | Control |
| --- | --- | --- |
| 139 | `color_filter_enabled` | Colour Filter ON/OFF |
| 140 | `color_filter_sweep` | Colour Filter SWEEP (bipolar LP/HP) |
| 141 | `color_filter_resonance` | Colour Filter RES |
| 142 | `bus_glue_enabled` | Bus Glue ON/OFF |
| 143 | `bus_glue_threshold` | Bus Glue THRESH |
| 144 | `bus_glue_mix` | Bus Glue MIX |
| 145 | `deck_a_fx_enabled` | Deck A FX ON/OFF |
| 146 | `deck_b_fx_enabled` | Deck B FX ON/OFF |
| 147 | `phones_level` | Headphone PHONES trim |
| 148 | `siren_lfo_shape` | Dub Siren LFO shape (Sine / Square / Ramp Down / Ramp Up / Chopper / Clash) |
| 149–172 | Pad 9–16 gain, echo send, reverb send | Second sampler row |
| 173–188 | Pad 1–16 play mode | OneShot / Loop, learnable per pad |
| 189–204 | Pad 1–16 start | Normalized start ratio, rendered as a time readout |

The two **FX HOLD** paddles are extra MIDI **actions**, not parameters. Deck A FX HOLD and Deck B
FX HOLD bind as momentary actions from the paddle’s MIDI Learn path: a Note On/Off or a CC
value ≥64/<64 presses and releases the hold, and the binding persists as an action in the mapping
profile. They add no `ParamId` entries — `ParamId::COUNT` is 205 and preset schema v1 is
unchanged. The built-in Akai profile maps the second pad row (pads 9–16) to notes 43–50; presets
written before the 16-pad expansion load with the second row at its defaults.

Legacy `dub_drive_*` and `tremolo_*` keys still deserialize and round-trip for old presets and
mapping profiles, but those inserts are inert and are not offered as active learn targets.

Sound presets live beside the mapping as `preset.json`. The top utility bar has a **PRESET**
dropdown plus `SAV`, `LOD`, `EXP` and `IMP` buttons: factory recalls, config-directory save/load,
and file dialogs for export/import. The active skin and 1-/2-deck layout persist in
`settings.json`; the crate list persists as `crate.json` in the same directory. Output, PHONES OUT
and deck-input device choices also persist. A pre-selector settings file loads with PHONES OUT set
to Off/Split, and a pre-v2 settings file resets the saved output once so that first launch starts
on System Default.

## Crate

Press **CRATE** on a deck header or `Tab` to open that deck's crate drawer; switch crates with the
**DECK A** / **DECK B** tabs. **ADD FOLDER** scans recursively off the UI thread for WAV, MP3, FLAC,
M4A/AAC, OGG, OPUS, AIFF and AIF files; **ADD FILES** adds a multi-file selection. Dropping audio
or a folder straight onto a deck, the open drawer or a sample pad uses the same ingestion path.

Scanned roots appear as expandable folder rows with chevrons, indentation and a recursive track
count; closed folders cost one row, and opening a track from a closed folder expands its ancestors
first. Empty and artwork-only subfolders are pruned, so an empty or non-audio drop does not add a
dead `0 TRK` root; the footer explains why nothing was added. Rows show the title, format or cached
duration, with a selected border and a green loaded border. Double-click, `Enter` or **LOAD** loads
the highlighted track through the background decoder into the drawer's deck. `Up`/`Down`,
**PREV**/**NEXT**, and the MIDI crate actions wrap through the visible rows. **AUTO-NEXT** loads
and plays that crate's next track when its deck ends with Loop and A/B loop off. Both lists,
selected/loaded rows, folder roots and Auto-Next states are stored in the schema-v2 `crate.json`;
an older single-crate file is migrated into Deck A automatically, and folder expansion state is
runtime-only.

## Module presets

Each effect panel header carries a compact preset selector: chevron buttons step through the
registry, and clicking the name opens the full list. The active name turns accent-coloured;
turning any knob in that module adds a `*` and dims the name until the next preset is recalled.

- **Dub Siren (20):** Lickshot (Classic Yard), Roots Whoop, Slow Wail, Laser Zap, Two-Tone Claxon,
  Chopper, Machine Gun, Sub Foghorn, Space UFO, Dub Chirp, Yard Beacon, Submarine Ping, Riser Siren,
  Ghost Signal, FX 16, Soundboy, Bristol, Jungle Call, Voltage and War Cry.
- **Tape Echo (6):** Classic Dub, Space Slap, Feedback Wash, Fast Skank, Dark Tape and Long Dub
  Throw.
- **Reverb (6):** Tubby Spring, Dark Tank, Yard Room, Cavern Wash, Dub Hall and Tight Splash.
- **Dub Filter (6):** Sub Sweep, Radio Skank, High-Pass Build, Master Tail LP, Master Wash HP and
  Bypass.

Module presets write only their own `ParamId` set, so a Siren recall leaves the isolator faders,
echo timing and reverb decay untouched. They are code-defined, so every value clamps to the
current `ParamSpec` range.

## Sample banks

Select **Reggae**, **Roots**, **Steppers**, **Grime**, **UK Garage** or **Wheels + FX** in the
sample player. Each selection replaces both rows together after decoding all 16 sounds. Every
preset is split into four categories of four pads, coloured in the theme's band order
(Matte: red, yellow, green, blue).
Keep `Library` beside `slktr.exe`. Each folder under `Library/Presets` contains
16 numbered sounds. For example, `Library/Presets/UK Garage/15 - What.flac` loads
as pad 15, labelled WHAT. The number and filename set the order and display name.
No configuration file is needed. See `Library/PRESETS.md` for keys, chords and tempos,
`Library/PADS.md` for assignments and `Library/CREDITS.txt` for recording credits.

The six presets ship as numbered stereo **24-bit / 48 kHz FLAC** files, one directory
per preset. A single gain adjustment per sound targets −18 LUFS in its loudest 400 ms
(the whole clip for shorter hits), with a −3 dBFS sample-peak ceiling. Transient-heavy
pads can land below target. FLAC preserves the resulting PCM without compressing dynamics.

In the source tree, `assets/presets` holds the rendered sounds and guide.
Run `python scripts/build_yard_tapes.py` to build `dist/Yard-Presets.zip` and
the offline audition page `dist/Yard-Tapes.html` from the checked-in FLACs,
manifests and demo. This requires only Python’s standard library.

## Project layout

| Path | Purpose |
| --- | --- |
| `assets/slktr.ico` | Windows executable icon and version resource |
| `src/main.rs` | App state, transport, drag-drop, MIDI/preset/crate wiring, keyboard, recording, polling |
| `src/crate_list.rs` | Supported-file filtering, recursive scan, folder tree and crate JSON |
| `src/drop_files.rs` | OS drop targets, path classification and hover routing |
| `src/view.rs` | Rune control surface entry point; layout lives in `src/ui/` |
| `src/ui/deck.rs` | Single-deck strip, dual-deck bay, waveforms and deck transport |
| `src/ui/master.rs` | Option 2 master strip/centre, segmented meters, inserts, cue and crossfader |
| `src/ui/panels.rs` | Per-deck isolators, echo, reverb, dub filter, aux punch and siren racks |
| `src/ui/controls.rs` | Knobs, faders, chips, dropdowns and segmented LED ladders |
| `src/ui/theme.rs` | Matte, Rasta, Vintage Preamp and Vintage Rasta palettes |
| `src/ui/sampler.rs` | Pad grid, selected-pad editor and load/clear |
| `src/preset.rs` | Sound presets, module banks, mapping profiles and persisted `settings.json` |
| `src/ui/learn.rs` | MIDI learn status, clear and mapping-profile actions |
| `src/ui/presets.rs` | Factory preset dropdown and preset-file controls |
| `src/ui/crate_panel.rs` | Folder-tree crate drawer, selection and track loading |
| `src/midi/mod.rs` | MIDI port connection and event queue |
| `src/midi/mapping.rs` | Mapping table, built-in 8-fader profile and MIDI learn bindings |
| `src/audio/engine.rs` | Real-time graph, parameters, transport, routing, FX gates and recorder |
| `src/audio/graph.rs` | Lock-free phone cue ring, linear resampler and drift-compensated fill servo |
| `src/audio/inserts.rs` | Master Colour Filter and Bus Glue compressor |
| `src/audio/deck.rs` | Fractional playhead, varispeed pitch, cue/loop and backspin support |
| `src/audio/input.rs` | Per-deck live input controller, SPSC rings, resampler and stats |
| `src/audio/meter.rs` | Meter bus, peak/RMS/GR publication and segmented meter frames |
| `src/audio/biquad.rs` | Biquads, Linkwitz-Riley sections, smoothers |
| `src/audio/filter.rs` | Dub filter mode/routing and punch send bandpasses |
| `src/audio/siren.rs` | Band-limited carriers, five LFO shapes and momentary envelope |
| `src/audio/sampler.rs` | Polyphonic sample-pad voices, per-pad sends and async bank |
| `src/audio/tape_echo.rs` | Fractional delay line, tape echo and tempo divisions |
| `src/audio/spring_reverb.rs` | Dispersive spring-tank reverb |
| `src/audio/reverb.rs` | Stereo Freeverb-style room reverb |
| `src/audio/svf.rs` | TPT state-variable filter |
| `src/audio/track.rs` | Decode, normalize, resample and 384-bucket peak overview |
| `src/audio/demo.rs` | Generated demo riddim |

## Known gaps

- Pitch is varispeed, not key-lock/time-stretch. A separate-device phone cue uses a linear
  resampler with a small fill servo rather than a full asynchronous sample-rate converter.
- No MIDI Out LED feedback, pickup mode or 14-bit CC pairs yet.
- Crossover frequencies live in `ParamStore` and update the DSP, but have no UI controls yet.
- No graphic/parametric EQ, per-band compressor, distortion or per-band FX beyond echo/reverb
  sends. The master inserts are the Colour Filter and Bus Glue only.
- Bus Glue has no make-up gain, so a hot signal with a high mix can lower the settled level. The
  Colour Filter is master-only and is bypassed by a deck whose FX switch is off.
- Both decks share the same echo and reverb engines; the per-deck gate only removes a deck’s input,
  and there are no independent per-deck delay lines or per-deck return meters.
- The spring reverb is an algorithmic dispersion model, not a sampled impulse response.
- Sample pads are one-shots: no pitch, reverse, time-stretch or per-pad loop mode.
- The siren is a single carrier oscillator; there is no dual-tone or harmonic-stack mode.
- No playlist or key-lock/time-stretch.
- Live input resampling is linear, and clock drift is surfaced through underrun/overrun counters
  rather than a full asynchronous sample-rate converter.
- Tracks are decoded fully into memory on a worker. Rune's clip limit is about 11 minutes of
  stereo 48 kHz; long DJ sets need a streaming decoder.
- Recording is capped at three minutes and uses a `try_lock` tap; a ring buffer is the right fix.
- Rune is pre-release. The app is pinned to a `dev` revision and must be checked against new Rune
  bundles before upgrading.
- No installers, code signing or auto-update yet. The Windows distribution is a portable x64
  zip built by `scripts/package-release.ps1`; other platforms build from source.
- Tested on Windows 11 only. Rune supports macOS and Linux, but the audio and MIDI paths need a
  pass on each platform.

## Roadmap

1. **Controller feedback and expansion.** MIDI Out LED feedback, 14-bit CC, pickup mode and a
   profile library.
2. **Inputs and routing.** Phono/mic gain, four input channels, full ASRC.
3. **Preset library and session recovery.** Multi-preset browser, sample-set bundles and
   last-session restore.
4. **More preamp.** Adjustable crossover UI, graphic EQ, parametric EQ, input drive.
5. **Recording improvements.** Background ring buffer, longer takes, stem export.
6. **Packaging.** Signed macOS/Windows bundles, GitHub Releases, first-run audio setup.
7. **Differentiation.** Optional stem mode (drums/bass/instrument/vocal), user-installable skin
   files and a mapping library.

## Independence and naming

SLKTR is an independent clean-room project. It does not include Amp FreQQ code, presets,
sample packs, artwork, documentation or UI assets. Public product descriptions were used only to
understand the category and the musical workflow. “Amp FreQQ” is the trademark of Slawter Studios
Ltd; it is used here only to describe the reference product. Do not use their name, logo, overlay
art or sample collections in a SLKTR build or listing.

The demo riddim is synthesized at runtime and is covered by this project's MIT license. Any user
sample packs or factory content added later need an explicit license.

## Content and attribution

- The demo riddim is generated procedurally in `src/audio/demo.rs`.
- The six sample presets combine original synthesis with recorded instruments, effects
  and voices. See `Library/CREDITS.txt` for sources and terms. **Fire And Burn** by
  mushino is CC BY 4.0 and requires attribution when reused.
- Factory presets are code-defined parameter sets in `src/preset.rs`; no external preset packs are
  bundled.
- The application icon is an original SLKTR asset generated for this project.
- Rune and the Rust dependencies remain under their own upstream licenses. SLKTR links them but
  does not relicense them.
- User sound presets, mapping profiles, recordings and recovered WAV files are created by the user
  and belong to the user.

## License

MIT © 2026 Desik. See [LICENSE](LICENSE). The Windows package’s `LICENSE` also
includes the OpenMono font (SIL OFL 1.1) and icon glyph notices (Apache 2.0).

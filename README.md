# SLKTR

An open-source, native dub station for playing finished tracks through a sound-system-style
preamp. Built in Rust with [Rune](https://github.com/anomalyco/rune).

![SLKTR](.github/screenshots/slktr.png)

**Status: 0.2.0 Phase 1 — toggleable 1-deck preamp and 2-deck DJ console.** SLKTR is not a
finished Amp FreQQ replacement. It is a clean-room exploration of the same idea: one or two decks
into a sound-system preamp with independent per-deck isolators, per-deck FX sends, a tape echo,
spring and room reverbs, a resonant filter, a siren and a sampler, all playable from one window.
The name comes from the selector at a sound system — the person who picks and plays the records.

Amp FreQQ is a commercial product by Slawter Studios Ltd. SLKTR is independent and is not
affiliated with or endorsed by them. See [Independence and naming](#independence-and-naming).

The architecture audit and staged integration plan live in
[docs/TECHNICAL-AUDIT.md](docs/TECHNICAL-AUDIT.md). Phase status is recorded in
[docs/PHASE-0.md](docs/PHASE-0.md), [docs/PHASE-1.md](docs/PHASE-1.md),
[docs/PHASE-2.md](docs/PHASE-2.md), [docs/PHASE-3.md](docs/PHASE-3.md),
[docs/PHASE-4.md](docs/PHASE-4.md), [docs/PHASE-5.md](docs/PHASE-5.md),
[docs/PHASE-6.md](docs/PHASE-6.md), [docs/PHASE-7.md](docs/PHASE-7.md) and
[docs/PHASE-1-02.md](docs/PHASE-1-02.md) (0.2.0 Phase 1).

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
  loop, A/B loop points, cue marker, position display, dB gain and ±12% varispeed. Deck A starts
  with the generated demo; Deck B starts empty.
- **Blend/Cut crossfader** from full Deck A to full Deck B, with per-sample gain smoothing and a
  double-click centre reset.
- **Momentary pitch nudge** at ±3.5% on top of varispeed, with a smooth return to the base pitch on
  release.
- **Headphone cue bus** with per-deck cue toggles, CUE MIX and split-mono monitoring: master on the
  left ear, cue/master blend on the right, behind a protective ceiling.
- Load and play **WAV, MP3, FLAC, M4A/AAC, Ogg, Opus and AIFF** files, decoded on a background
  worker with a visible loading state.
- **Varispeed deck pitch** at ±12%, with linear fractional-frame interpolation.
- **Cue point** and optional **A/B loop** points alongside the full-track loop.
- A generated **demo riddim** so the instrument is playable before loading anything.
- **Independent four-way, phase-coherent Linkwitz-Riley 24 dB/oct isolators** for Deck A and
  Deck B (sub, bass, mids, tops) at 90 Hz / 300 Hz / 3 kHz, each with per-band dB gain from −∞ to
  +12 dB, latching and momentary kills, and its own post-gain/post-kill peak meters.
- **Per-deck post-isolator echo and reverb sends**, plus global sends and momentary **punch-in
  bandpasses** that grab a pre-kill frequency slice from the music sum.
- **Tape echo** with time, feedback, tone, wow/flutter modulation and return, plus tap tempo and
  tempo-synced 1/4, dotted 1/8 and 1/8 repeats.
- **Selectable reverb:** a dispersive spring tank with decay/tone, or the Freeverb-style room.
- **Resonant dub filter** with low-pass, high-pass and band-pass modes, smoothed cutoff/resonance
  and music-only/master routing. Echo and reverb returns survive kills and, by default, filter
  sweeps.
- **Dub siren** with 12 presets, sine/square/sawtooth/triangle waveforms, pitch/rate/depth,
  a momentary de-clicked FIRE gate, optional latch, dry level and echo/reverb sends.
- **Dub Drive and Tremolo** on the master bus before the limiter: blend in soft saturation
  with Drive/Mix or pulse the entire mix with Rate/Depth.
- **ON/OFF on every effects rack module** preserves the controls' settings. Tape Echo and
  Reverb fade out their returns and stop taking input; Aux Punch bypasses its punch buttons
  and global send trims while leaving individual sends active. Dub Drive and Tremolo start off.
- **8-pad polyphonic sample player** with targeted per-pad load/clear, per-pad gain and
  echo/reverb sends, click-free retrigger/steal and a `DIRECT` / `THRU KILLS` isolator-routing
  switch.
- **Live hardware input** through a lock-free SPSC ring, with device selection, a safety-off
  default, underrun/overrun counters, sample-rate conversion and **THRU / Deck A / Deck B** routing.
- **Source bus** with independent dB deck gains, per-deck isolators, crossfader law and
  `INPUT_GAIN`. Thru input bypasses the isolators; deck-routed input passes through the selected
  deck’s bands and crossfader.
- **Master-bus recording** to 32-bit float WAV (up to three minutes).
- **Master bus** with dB gain, a 3 ms lookahead brickwall limiter at −0.3 dBFS, independent L/R
  peak and RMS meters, gain-reduction readout and a held clip indicator.
- **Built-in 8-fader + master map**: faders 1–4 Deck A bands, faders 5–8 Deck B bands, fader 9
  master, plus crossfader, deck sends, effect knobs, kills, sample pads and transport. Any
  controller that sends the same CCs works.
- **Toggleable 1-deck preamp and 2-deck DJ layouts**, persisted with the active skin in
  `settings.json`. The 1-deck layout forces the hidden crossfader to full Deck A.
- **Four matte hardware skins**: Matte charcoal, Pitch Black / Rasta sound-system LEDs, warm
  Vintage Preamp, and aged Vintage Rasta (ROOTS), with sharp 1–2 px silkscreen geometry and
  recessed wells.
- **MIDI learn and mapping profiles**: click **MIDI LEARN**, click a control, then send a CC or
  Note. Absolute/relative CC, momentary/toggle Notes, built-in and user JSON profiles.
- **Sound presets**: factory Default, Heavy Dub and Siren/FX Ready, plus Save/Load in the user
  config directory and Export/Import through file dialogs.
- **Per-module effect presets**: code-defined Siren, Tape Echo, Reverb and Dub Filter presets
  recalled from each panel header without touching the rest of the rack.
- **DJ crate browser**: Deck A and Deck B each keep an independent crate — track list, folder
  roots, selection, loaded row and Auto-Next state. Add folders or files, scan large directories
  off the UI thread, persist both crates in `crate.json`, navigate with wrapping Prev/Next, and
  load with double-click or Enter. Auto-Next advances the deck's own crate when its loop is off.
- **Keyboard control**: Space Deck A play/pause, `K` Deck B play/pause, `1`–`4` Deck A latch
  kills, `5`–`8` Deck B latch kills, `Z`/`X`/`C`/`V` and Shift+`Z`/`X`/`C`/`V` momentary kills,
  `D`/`F` echo/reverb punch, `B` tap tempo, hold `S` for the siren, `L`/`O` deck loops, `A`/`G`
  and `H`/`J` deck cue set/jump, `[`/`]` and `-`/`=` momentary nudge, `\` toggles 1/2-deck layout,
  `/` cycles skins, `M` record, `Q W E R T Y U I` sample pads, arrows seek Deck A and Shift+arrows
  Deck B; `Tab` opens the crate, `Up`/`Down` navigate and `Enter` loads. See
  [docs/KEYBOARD.md](docs/KEYBOARD.md).
- Headless screenshots and tests (`--snap`), so UI changes can be checked without a display.

## Quickstart

1. Launch SLKTR. The demo riddim loads on Deck A; Deck B starts empty. Press `\` or use the
   header toggle for the 1-deck preamp layout; `/` cycles Matte, Rasta, Preamp and ROOTS.
2. Press `Space` or **PLAY** on Deck A, then cut the four bands with `1`–`4` or hold `Z`–`V`
   (Deck B: `5`–`8`, or Shift+`Z`–`V` for momentary kills).
3. Load a track with **LOAD** in either deck panel, or press `Tab` to open the **CRATE** and add a
   folder or files. Use the centre crossfader, `CUE SPLIT` and `CUE MIX` to monitor both decks.
4. Throw a hit into the echo with `D` (or the aux **PUNCH** button), and tap tempo with `B`.
5. Click **MIDI LEARN** for mapping, or use **DEF** / **DUB** / **FX** in the top utility bar for
   the factory sound presets. Try the `<` / `>` preset chips in the effect headers for module tones.

The full keyboard map is in [docs/KEYBOARD.md](docs/KEYBOARD.md). MIDI learn and preset files are
documented in [docs/MIDI-MAP.md](docs/MIDI-MAP.md).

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
Deck A ─ gain ─┐                         ┌─ Deck A 4-way LR4 isolator ─ band gain/kill ─┬─ A dry
               ├─ THRU / A / B routing ─┤                                                ├─ A echo send
Live input ────┘                         └─ Deck B 4-way LR4 isolator ─ band gain/kill ─┴─ A reverb send
Deck B ─ gain ───────────────────────────────────────────────────────────────────────────  B dry/sends

A dry * xfader_a + B dry * xfader_b + Thru input
    │
    ├─ pre-kill punch sum ─► echo/reverb bandpass punches
    ├─ per-deck echo/reverb sends ─► tape echo / spring-room returns
    ├─ dub siren ─► dry + sends
    └─ sample pads ─► direct or through Deck A kills + per-pad sends
    │
dry music ─────────────────► dub filter (music-only) ─┐
                                                      ├─ routing crossfade
dry music + echo + reverb ─► dub filter (master) ─────┘
                                                      │
     Dub Drive ─► Tremolo ─► master gain ─► limiter ─┬─► recorder (stereo master)
                                                    └─► normal stereo or split-mono monitor
                                                        (L master, R cue/master blend)
```

The engine reads parameters from atomics once per render block. The decoded deck tracks and sample
bank are swapped with `arc-swap`, so loading a file never locks the audio callback. The callback takes
one uncontended mutex around the DSP state (Rune's `on_render` callback is an `Fn`) and a
`try_lock` for the recording tap; there is no per-sample heap allocation.

## MIDI

The default map is an 8-fader + master layout: faders 1–4 are Deck A bands, 5–8 are Deck B bands
and fader 9 is master, with crossfader, deck sends and effect controls on the knobs. See
[docs/MIDI-MAP.md](docs/MIDI-MAP.md). The status line in the footer shows the connected port;
**RESCAN** drops and reopens the connection.

**MIDI LEARN** in the top utility bar arms MIDI learn. Click a control, then move a controller or
send a Note On; the next message is bound to that parameter. Backspace/Delete or the learn bar’s **CLEAR** removes the
armed parameter’s bindings. Mappings auto-save to the platform config directory
(`SLKTR/mapping.json` on Windows, `slktr/mapping.json` under the XDG config directory on
Linux, and `Application Support/SLKTR/mapping.json` on macOS). The learn bar also exposes
built-in reset, save/load and JSON export/import.

Sound presets live beside it as `preset.json`. The top utility bar has `DEF`, `DUB`, `FX`, `SAV`,
`LOD`, `EXP` and `IMP` buttons: factory presets, config-directory save/load, and file dialogs for
export/import. The active skin and 1-/2-deck layout persist in `settings.json`; the crate list
persists as `crate.json` in the same directory. Output and deck-input device choices also persist,
except that upgrading a pre-v2 settings file resets the saved output once so that first launch
starts on System Default.

## Crate

Press **CRATE** on a deck header (or the top utility bar) or `Tab` to open that deck's crate
drawer; switch crates with the **DECK A** / **DECK B** tabs. **ADD FOLDER** scans recursively
off the UI thread for WAV, MP3, FLAC, M4A/AAC, OGG, OPUS, AIFF and AIF files; **ADD FILES** adds a
multi-file selection. Rows show the title, format or cached duration, with a blue selected border
and a green loaded border. Double-click, `Enter` or **LOAD** loads the highlighted track through
the background decoder into the drawer's deck. `Up`/`Down`, **PREV**/**NEXT**, and the MIDI crate
actions wrap through the active list. **AUTO-NEXT** loads and plays that crate's next track when
its deck ends with Loop and A/B loop off. Both lists, selected/loaded rows, folder roots and
Auto-Next states are stored in the versioned `crate.json`; an older single-crate file is migrated
into Deck A automatically.

## Module presets

Each effect panel header carries a compact preset selector: chevron buttons step through the
registry, and clicking the name opens the full list. The active name turns accent-coloured;
turning any knob in that module adds a `*` and dims the name until the next preset is recalled.

- **Dub Siren:** Lickshot (Classic Yard), Slow Wail, Laser Zap, Foghorn, Dub Chirp, Yard Beacon,
  Submarine, 8-Bit Alarm, Ghost Signal, Space Rattle, High Whistle and Motor Pulse.
- **Tape Echo:** Classic Dub, Space Slap, Feedback Wash, Fast Skank.
- **Reverb:** Tubby Spring, Dark Tank, Yard Room, Cavern Wash.
- **Dub Filter:** Sub Sweep, Radio Skank, High-Pass Build, Bypass.

Module presets write only their own `ParamId` set, so a Siren recall leaves the isolator faders,
echo timing and reverb decay untouched. They are code-defined, so every value clamps to the
current `ParamSpec` range.

## Project layout

| Path | Purpose |
| --- | --- |
| `assets/slktr.ico` | Windows executable icon and version resource |
| `src/main.rs` | App state, transport, MIDI/preset/crate wiring, keyboard, recording, polling |
| `src/crate_list.rs` | Supported-file filtering, recursive scanning and crate JSON |
| `src/view.rs` | Rune control surface entry point; layout lives in `src/ui/` |
| `src/ui/deck.rs` | Single-deck strip, dual-deck bay, per-deck isolator layout and crossfader |
| `src/ui/master.rs` | Master strip/centre, stereo meter, clip reset and headphone cue controls |
| `src/ui/panels.rs` | Per-deck isolators, echo, reverb, dub filter, aux punch and siren racks |
| `src/ui/theme.rs` | Matte, Rasta, Vintage Preamp and Vintage Rasta palettes |
| `src/ui/sampler.rs` | Pad grid, selected-pad editor and load/clear |
| `src/preset.rs` | Sound presets, mapping profiles and persisted `settings.json` |
| `src/ui/learn.rs` | MIDI learn status, clear and mapping-profile actions |
| `src/ui/presets.rs` | Factory preset and preset-file controls |
| `src/ui/crate_panel.rs` | Scrollable crate drawer, selection and track loading |
| `src/ui/sources.rs` | Deck gain/pitch, cue/loop controls, input picker and gain |
| `src/midi/mod.rs` | MIDI port connection and event queue |
| `src/midi/mapping.rs` | Mapping table, built-in 8-fader profile and MIDI learn bindings |
| `src/preset.rs` | Versioned sound presets, mapping profiles and config-dir files |
| `src/audio/engine.rs` | Real-time graph, parameters, transport, routing and recorder |
| `src/audio/deck.rs` | Fractional playhead, varispeed pitch and cue/loop transport support |
| `src/audio/input.rs` | Live input controller, SPSC ring, resampler and input stats |
| `src/audio/biquad.rs` | Biquads, Linkwitz-Riley sections, smoothers |
| `src/audio/filter.rs` | Dub filter mode/routing and punch send bandpasses |
| `src/audio/siren.rs` | Band-limited siren waveforms and momentary envelope |
| `src/audio/sampler.rs` | Polyphonic sample-pad voices, per-pad sends and async bank |
| `src/audio/tape_echo.rs` | Fractional delay line, tape echo and tempo divisions |
| `src/audio/spring_reverb.rs` | Dispersive spring-tank reverb |
| `src/audio/reverb.rs` | Stereo Freeverb-style room reverb |
| `src/audio/svf.rs` | TPT state-variable filter |
| `src/audio/track.rs` | Decode, normalize and resample to stereo 48 kHz |
| `src/audio/demo.rs` | Generated demo riddim |

## Known gaps

- Pitch is varispeed, not key-lock/time-stretch. The headphone cue shares the main stereo output
  through split-mono monitoring; a separate cue output device is not implemented yet.
- No MIDI Out LED feedback, pickup mode or 14-bit CC pairs yet.
- Crossover frequencies live in `ParamStore` and update the DSP, but have no UI controls yet.
- No graphic/parametric EQ, compressor, distortion or per-band FX beyond echo/reverb sends.
- The aux buses have no dedicated meters yet; the band and master meters show the summed output.
- The spring reverb is an algorithmic dispersion model, not a sampled impulse response.
- Sample pads are one-shots: no pitch, reverse, time-stretch or per-pad loop mode.
- The siren is a single oscillator; there is no dual-tone or harmonic-stack mode.
- No playlist or key-lock/time-stretch.
- No waveform peak extraction, segmented LED ladders or draggable folder tree yet; those are the
  next Phase 3/4 additions.
- Live input resampling is linear, and clock drift is surfaced through underrun/overrun counters
  rather than a full asynchronous sample-rate converter.
- Tracks are decoded fully into memory on a worker. Rune's clip limit is about 11 minutes of
  stereo 48 kHz; long DJ sets need a streaming decoder.
- Recording is capped at three minutes and uses a `try_lock` tap; a ring buffer is the right fix.
- Rune is pre-release. The app is pinned to a `dev` revision and must be checked against new Rune
  bundles before upgrading.
- No installers, code signing or auto-update. The 0.2.0 distribution is the source tree and the
  `target/release/slktr` executable.
- Tested on Windows 11 only. Rune supports macOS and Linux, but the audio and MIDI paths need a
  pass on each platform.

## Roadmap

1. **Controller feedback and expansion.** MIDI Out LED feedback, 14-bit CC, pickup mode and a
   profile library.
2. **Inputs and routing.** Cue output, phono/mic gain, four input channels, full ASRC.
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

- The demo riddim is generated procedurally in `src/audio/demo.rs`; no third-party samples are
  bundled.
- Factory presets are code-defined parameter sets in `src/preset.rs`; no external preset packs are
  bundled.
- The application icon is an original SLKTR asset generated for this project.
- Rune and the Rust dependencies remain under their own upstream licenses. SLKTR links them but
  does not relicense them.
- User sound presets, mapping profiles, recordings and recovered WAV files are created by the user
  and belong to the user.

## License

MIT © 2026 Desik. See [LICENSE](LICENSE).

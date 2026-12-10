# SLKTR

An open-source, native dub station for playing finished tracks through a sound-system-style
preamp. Built in Rust with [Rune](https://github.com/anomalyco/rune).

![SLKTR](.github/screenshots/slktr.png)

**Status: 0.1.0 source release.** SLKTR is not a finished Amp FreQQ replacement. It is a
clean-room exploration of the same idea: four frequency bands, per-band effects sends, a tape
echo, spring and room reverbs, a resonant filter, a siren and a sampler, all playable from one
window. The name comes from the selector at a sound system — the person who picks and plays the
records.

Amp FreQQ is a commercial product by Slawter Studios Ltd. SLKTR is independent and is not
affiliated with or endorsed by them. See [Independence and naming](#independence-and-naming).

The architecture audit and staged integration plan live in
[docs/TECHNICAL-AUDIT.md](docs/TECHNICAL-AUDIT.md). Phase status is recorded in
[docs/PHASE-0.md](docs/PHASE-0.md), [docs/PHASE-1.md](docs/PHASE-1.md),
[docs/PHASE-2.md](docs/PHASE-2.md), [docs/PHASE-3.md](docs/PHASE-3.md),
[docs/PHASE-4.md](docs/PHASE-4.md), [docs/PHASE-5.md](docs/PHASE-5.md),
[docs/PHASE-6.md](docs/PHASE-6.md) and [docs/PHASE-7.md](docs/PHASE-7.md).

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

- Load and play **WAV, MP3, FLAC, M4A/AAC, Ogg, Opus and AIFF** files, decoded on a background
  worker with a visible loading state.
- **Varispeed deck pitch** at ±12%, with linear fractional-frame interpolation.
- **Cue point** and optional **A/B loop** points alongside the full-track loop.
- A generated **demo riddim** so the instrument is playable before loading anything.
- **Four-way, phase-coherent Linkwitz-Riley 24 dB/oct isolator** (sub, bass, mids, tops) at
  90 Hz / 300 Hz / 3 kHz, with per-band dB gain from −∞ to +12 dB, latching and momentary kills,
  and post-gain/post-kill peak meters.
- **Per-band echo and reverb sends** — the part that makes the frequency bands feel like a
  preamp rather than a DJ EQ — plus global sends and momentary **punch-in bandpasses** that grab a
  frequency slice from the post-crossover music sum.
- **Tape echo** with time, feedback, tone, wow/flutter modulation and return, plus tap tempo and
  tempo-synced 1/4, dotted 1/8 and 1/8 repeats.
- **Selectable reverb:** a dispersive spring tank with decay/tone, or the Freeverb-style room.
- **Resonant dub filter** with low-pass, high-pass and band-pass modes, smoothed cutoff/resonance
  and music-only/master routing. Echo and reverb returns survive kills and, by default, filter
  sweeps.
- **Dub siren** with sine, square and band-limited sawtooth waveforms, pitch/rate/depth, a
  momentary de-clicked FIRE gate, optional latch, dry level and echo/reverb sends.
- **8-pad polyphonic sample player** with targeted per-pad load/clear, per-pad gain and
  echo/reverb sends, click-free retrigger/steal and a `DIRECT` / `THRU KILLS` isolator-routing
  switch.
- **Live hardware input** through a lock-free SPSC ring, with device selection, a safety-off
  default, underrun/overrun counters and sample-rate conversion.
- **Source bus** that sums the deck and live input before the isolator, with independent
  dB-scaled `DECK_GAIN` and `INPUT_GAIN`.
- **Master-bus recording** to 32-bit float WAV (up to three minutes).
- **Master bus** with dB gain, a 3 ms lookahead brickwall limiter at −0.3 dBFS, independent L/R
  peak and RMS meters, gain-reduction readout and a held clip indicator.
- **Akai MIDI Mix default map**: four band faders, master fader, eight send knobs, eight effect
  knobs, kills, sample pads and transport. Any controller that sends the same CCs works.
- **MIDI learn and mapping profiles**: click `LEARN`, click a control, then send a CC or Note.
  Absolute/relative CC, momentary/toggle Notes, built-in and user JSON profiles.
- **Sound presets**: factory Default, Heavy Dub and Siren/FX Ready, plus Save/Load in the user
  config directory and Export/Import through file dialogs.
- **Per-module effect presets**: code-defined Siren, Tape Echo, Reverb and Dub Filter presets
  recalled from each panel header without touching the rest of the rack.
- **DJ crate browser**: add folders or files, scan large directories off the UI thread, persist
  `crate.json`, navigate with wrapping Prev/Next, and load with double-click or Enter. Auto-Next
  advances through the crate when the deck loop is off.
- **Keyboard control**: Space play/pause, `1`–`4` latch kills, `Z`/`X`/`C`/`V` momentary kills,
  `D`/`F` echo/reverb punch, `B` tap tempo, hold `S` for the siren, `L` loop, `M` record,
  `Q W E R T Y U I` sample pads, arrows seek; `Tab` opens the crate, `Up`/`Down` navigate and
  `Enter` loads. See [docs/KEYBOARD.md](docs/KEYBOARD.md).
- Headless screenshots and tests (`--snap`), so UI changes can be checked without a display.

## Quickstart

1. Launch SLKTR. The demo riddim loads automatically.
2. Press `Space` or **PLAY**, then cut the four bands with `1`–`4` or hold `Z`–`V`.
3. Load a track with **LOAD AUDIO** in the footer, or press `Tab` to open the **CRATE** and add a
   folder or files.
4. Throw a hit into the echo with `D` (or the aux **PUNCH** button), and tap tempo with `B`.
5. Click **LEARN** for MIDI learn, or use **DEF** / **DUB** / **FX** in the sampler header for the
   factory sound presets. Try the `<` / `>` preset chips in the effect headers for module tones.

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
cargo run -- --snap target/slktr.png --size 1280x820
```

The first build is large because Rune pulls its GPU, text and media stack. A debug build is fine
for development, but the demo loop takes noticeably longer to generate. If the audio device cannot
be opened, the UI starts with a silent output so controls and headless tooling remain usable.

## Signal path

```
deck file / live input (SPSC ring)
    │
    ├─ DECK_GAIN / INPUT_GAIN source sum
    │
    ├─ four-way phase-coherent Linkwitz-Riley split (90 / 300 / 3000 Hz)
    │      ├─ per-band dB gain + kill ─────────────► dry music bus
    │      ├─ per-band echo send ─────► tape echo ─► echo return
    │      ├─ per-band reverb send ───► spring/room ► reverb return
    │      └─ crossover sum ─► punch bandpass ─────► global send bus
    │
    ├─ dub siren ──────────────────────────────────► dry bus + echo/reverb sends
    └─ sample pads ── direct or through-kills ─────► dry bus + per-pad sends

dry music ─────────────────► dub filter (music-only) ─┐
                                                      ├─ routing crossfade
dry music + echo + reverb ─► dub filter (master) ─────┘
                                                      │
                          master gain ─► limiter ─► output / recorder
```

The engine reads parameters from atomics once per render block. The decoded track and sample bank
are swapped with `arc-swap`, so loading a file never locks the audio callback. The callback takes
one uncontended mutex around the DSP state (Rune's `on_render` callback is an `Fn`) and a
`try_lock` for the recording tap; there is no per-sample heap allocation.

## MIDI

The default map follows the Akai MIDI Mix. See [docs/MIDI-MAP.md](docs/MIDI-MAP.md). The status
line in the footer shows the connected port; **RESCAN** drops and reopens the connection.

**LEARN** opens MIDI learn. Click a control, then move a controller or send a Note On; the next
message is bound to that parameter. Backspace/Delete or the learn bar’s **CLEAR** removes the
armed parameter’s bindings. Mappings auto-save to the platform config directory
(`SLKTR/mapping.json` on Windows, `slktr/mapping.json` under the XDG config directory on
Linux, and `Application Support/SLKTR/mapping.json` on macOS). The learn bar also exposes
built-in reset, save/load and JSON export/import.

Sound presets live beside it as `preset.json`. The sampler header has `DEF`, `DUB`, `FX`, `SAV`,
`LOD`, `EXP` and `IMP` buttons: factory presets, config-directory save/load, and file dialogs for
export/import. The crate list persists as `crate.json` in the same directory.

## Crate

Press **CRATE** in the header or `Tab` to open the crate drawer. **ADD FOLDER** scans recursively
off the UI thread for WAV, MP3, FLAC, M4A/AAC, OGG, OPUS, AIFF and AIF files; **ADD FILES** adds a
multi-file selection. Rows show the title, format or cached duration, with a blue selected border
and a green loaded border. Double-click, `Enter` or **LOAD** loads the highlighted track through
the background decoder. `Up`/`Down`, **PREV**/**NEXT**, and the MIDI crate actions wrap through the
list. **AUTO-NEXT** loads and plays the next track when the deck ends with Loop and A/B loop off.
The last list, selected row, folder roots and Auto-Next state are stored in `crate.json`.

## Module presets

Each effect panel header carries a compact preset selector: `<` and `>` step through the registry,
and clicking the name cycles forward. The active name turns accent-coloured; turning any knob in
that module adds a `*` and dims the name until the next preset is recalled.

- **Dub Siren:** Lickshot (Classic Yard), Slow Wail, Laser Zap, Foghorn, Dub Chirp.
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
| `src/ui/panels.rs` | Isolator, echo, reverb, dub filter, aux sends and siren racks |
| `src/ui/sampler.rs` | Pad grid, selected-pad editor, load/clear and recording |
| `src/ui/learn.rs` | MIDI learn status, clear and mapping-profile actions |
| `src/ui/presets.rs` | Factory preset and preset-file controls |
| `src/ui/crate_panel.rs` | Scrollable crate drawer, selection and track loading |
| `src/ui/sources.rs` | Deck gain/pitch, cue/loop controls, input picker and gain |
| `src/midi/mod.rs` | MIDI port connection and event queue |
| `src/midi/mapping.rs` | Mapping table, built-in Akai profile and MIDI learn bindings |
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

- No dual deck or headphone cue bus. Pitch is varispeed, not key-lock/time-stretch.
- No MIDI Out LED feedback, pickup mode or 14-bit CC pairs yet.
- Crossover frequencies live in `ParamStore` and update the DSP, but have no UI controls yet.
- No graphic/parametric EQ, compressor, distortion or per-band FX beyond echo/reverb sends.
- The aux buses have no dedicated meters yet; the band and master meters show the summed output.
- The spring reverb is an algorithmic dispersion model, not a sampled impulse response.
- Sample pads are one-shots: no pitch, reverse, time-stretch or per-pad loop mode.
- The siren is a single oscillator; there is no dual-tone or harmonic-stack mode.
- No cue output routing (the cue marker is transport-only) and no playlist.
- Live input resampling is linear, and clock drift is surfaced through underrun/overrun counters
  rather than a full asynchronous sample-rate converter.
- Tracks are decoded fully into memory on a worker. Rune's clip limit is about 11 minutes of
  stereo 48 kHz; long DJ sets need a streaming decoder.
- Recording is capped at three minutes and uses a `try_lock` tap; a ring buffer is the right fix.
- Rune is pre-release. The app is pinned to a `dev` revision and must be checked against new Rune
  bundles before upgrading.
- No installers, code signing or auto-update. The 0.1.0 distribution is the source tree and the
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
7. **Differentiation.** Optional stem mode (drums/bass/instrument/vocal), community skins and a
   mapping library.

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

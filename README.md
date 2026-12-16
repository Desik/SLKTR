# SLKTR

**A free, open-source live dub station.** Play a tune, cut the bass for a bar and send the last snare into tape echo. SLKTR puts a four-band sound system preamp, two decks, tape echo, spring/room reverb, dub siren and a 16-pad sampler in one window—with virtual crates, BPM/key analysis, master clock sync, hot cues and MIDI Learn. Available for Windows x64, with an experimental Apple Silicon macOS build.

[Website](https://slktr.app) · [Releases](https://github.com/Desik/SLKTR/releases) · [Keyboard shortcuts](#keyboard-shortcuts) · [Sample guide](assets/presets/PADS.md) · [What’s new](CHANGELOG.md)

<p align="center">
  <a href="https://slktr.app">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://slktr.app/slktr.png">
      <source media="(prefers-color-scheme: light)" srcset="https://slktr.app/roots-slktr.png">
      <img alt="SLKTR two-deck dub console" src="https://slktr.app/roots-slktr.png" width="100%">
    </picture>
  </a>
</p>

<details>
<summary>1-Deck Preamp View</summary>
<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://slktr.app/one-deck.png">
    <source media="(prefers-color-scheme: light)" srcset="https://slktr.app/roots-one-deck.png">
    <img alt="SLKTR single-deck preamp view" src="https://slktr.app/roots-one-deck.png" width="100%">
  </picture>
</p>
</details>

## What’s new in 0.1.4

- **Virtual crates and imports.** Import Rekordbox XML libraries, Serato `.crate` files and
  M3U/M3U8 playlists alongside folder crates. Imported playlists support Previous/Next and
  auto-next, and missing tracks can be relinked in place.
- **Background track analysis.** Read embedded tags and analyze missing BPM, key and beat grids
  in the background, cached once per file fingerprint across both decks. Choose Standard, Camelot
  or Open Key notation and apply `x0.5`, `x1` or `x2` BPM overrides.
- **Master Clock, Sync, Key-Lock and Tape Echo CLK.** Elect either deck as master, sync tempo and
  beat phase on the other deck, lock pitch while changing speed with key-lock, and lock Tape Echo
  repeats to the master clock with `CLK`.
- **Hot cues, beat-grid editing and waveform overlays.** Four color-coded hot cues per deck
  (also learnable as MIDI actions), `SET 1` downbeat placement and ±10 ms grid nudge, plus
  beat-grid ticks, downbeat markers, hot-cue flags and a live beat/phase-lock indicator.
- **Harmonic crate search and BPM filtering.** Search local and virtual crates by title, artist,
  filename, folder or playlist; filter by compatible key or a ±6% window around 1×, ½× and 2×
  tempo; sort by BPM or Camelot key; and highlight exact, relative and adjacent keys against the
  master deck.
- **Crate library polish.** Run `ANALYZE`/`CANCEL` bulk analysis with progress and `QUEUED`
  readouts, relink missing imported tracks from a chosen folder, and type in search without
  triggering deck or sampler keyboard shortcuts.

## Get started on Windows

1. Under **Assets** on the [releases page](https://github.com/Desik/SLKTR/releases), choose the ZIP ending in `win-x64.zip`.
2. Extract the whole folder. Keep **Library** next to **slktr.exe** so the sample kits load. The kit guides and credits are also in **Library**.
3. Open **slktr.exe**. Check **OUT** at the top, turn your speakers down and press **Space**. Deck A comes with a demo riddim.

The portable build is tested on Windows 11 x64. It’s unsigned and needs no installer. macOS and Linux users can build from source using the instructions at the bottom.

## macOS (Experimental)

The experimental packaging workflow targets Apple Silicon and macOS 14 or later.
If a release includes `SLKTR-<version>-macos-arm64-experimental.zip`, extract it
and keep `SLKTR.app` intact. The bundle is ad hoc signed without Apple notarization.
Runtime testing on macOS is still pending.

## Try your first dub

- **Make some space.** Hold **X** to take the bass out of Deck A. Release it on the first beat of the next bar. Try **Z** and **X** together to cut the sub too.
- **Catch a snare.** Tap **B** in time with the tune, choose **SYNC** on Tape Echo, then hold **D** just for the snare hit. Let go and listen to the repeats.
- **Answer the echo.** Choose **Reggae** in the sample player and tap **T** for melodica. Hold **S** for a short burst of dub siren.
- **Play it back.** Press **M** to start and stop recording the master. Each take is a stereo WAV of up to three minutes.

## Bring your own music

**One deck or two.** Drag a track onto Deck A or choose **LIVE** for an audio input. Use **1 DECK** for a larger preamp, or switch to **2 DECK** to mix with the crossfader. Each deck has independent sub, bass, mids and tops controls. Both feed the same tape echo and spring or room reverb.

**Build a crate.** Press **Tab**, choose **ADD FOLDER**, then use the arrow keys and **Enter** to load a track. Each deck remembers its own crate. You can play WAV, MP3, FLAC, M4A/AAC, Ogg, Opus and AIFF. Pitch changes speed and key together unless **KEY** (key-lock) is enabled. For longer sets, load individual tracks.

**Import, analyze and harmonize.** Use **IMPORT** in the crate drawer to read Rekordbox XML, Serato `.crate` files or M3U/M3U8 playlists into virtual crates beside your folder crates. Embedded tags and background analysis fill in BPM, key and beat grids, cached once per file and shared across both decks. Choose Standard, Camelot or Open Key notation and apply `x0.5`, `x1` or `x2` per track. **ANALYZE**/**CANCEL** runs bulk analysis and **RELINK** finds moved files from imported crates. Search by title, artist, filename, folder or playlist; filter by compatible key or the `±6%` half/double-time BPM window; sort by BPM or Camelot key; and watch the key dots highlight exact, relative and adjacent matches against the master deck.

**Lock the clock and edit cues.** Choose **MASTER** on a deck, then **SYNC** the other deck to match tempo and beat phase; **KEY** keeps pitch steady while speed changes, and Tape Echo **CLK** locks repeats to the master clock. Each deck has four hot-cue pads plus **SET 1**, **-10** and **+10** to set the downbeat and nudge the beat grid by 10 ms, with beat-grid ticks, downbeat markers, hot-cue flags and the live phase-lock indicator drawn over the waveform.

**Cue the next tune.** Choose a second output under **PHONES OUT**, or use **Main Ch 3/4** on a four-channel interface. Press **A CUE** or **B CUE** and adjust **CUE MIX** in your headphones.

**Find your sounds.** Sound Crate includes six kits covering Reggae, Roots, Steppers, Grime, UK Garage and Wheels + FX. [Browse all 96 pads](assets/presets/PADS.md) or [check keys and tempos](assets/presets/PRESETS.md). Drop your own sound onto a pad, then use **EDIT PAD** to trim the start or loop it.

**Map a controller.** Click **MIDI LEARN**, select an on-screen control and move a knob or press a pad. Look for **MAPPED**, then turn Learn off. SLKTR remembers your bindings.

<a id="keyboard-shortcuts"></a>
<details>
<summary><strong>Keyboard shortcuts · Deck A, Deck B and shared controls</strong></summary>

| Action | Deck A | Deck B |
| --- | --- | --- |
| Play or pause | `Space` | `K` |
| Toggle sub, bass, mids or tops | `1 2 3 4` | `5 6 7 8` |
| Cut a band while held | `Z X C V` | `Shift` + `Z X C V` |
| Set cue / jump to cue | `A` / `G` | `H` / `J` |
| Loop | `L` | `O` |
| Nudge slower / faster | `[` / `]` | `-` / `=` |
| Backspin | `P` | `Shift` + `P` |

| Shared controls | Keys |
| --- | --- |
| Echo / reverb punch | `D` / `F` |
| Tap tempo / hold siren | `B` / `S` |
| Pads 1–8 / 9–16 | `Q W E R T Y U I` / hold `Shift` for row two |
| Record / open crate | `M` / `Tab` |
| Switch deck layout / cycle skins | `\` / `/` |

</details>

## Credits and license

SLKTR and its generated demo riddim are [MIT licensed](LICENSE). The bundled samples have [separate credits and terms](assets/presets/CREDITS.txt).

<details>
<summary><strong>For developers · Build, package, audio routing and MIDI</strong></summary>

SLKTR is written in Rust using [Rune](https://github.com/anomalyco/rune).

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

Build with `cargo build --release --locked`. On Apple Silicon, run
`bash scripts/package-macos.sh` to create an experimental macOS 14+ bundle in `dist/`.
The bundle uses an ad hoc signature and has no Apple notarization. Runtime audio and MIDI
testing on macOS is still pending.

### Linux

Install ALSA and the Rune runtime libraries. On Debian/Ubuntu:

```sh
sudo apt install libasound2-dev libxkbcommon0 libwayland-client0 libvulkan1 mesa-vulkan-drivers
```

Then build with `cargo build --release --locked`. Wayland and X11 are both supported by Rune; the
current source tree has not received the same runtime audio/MIDI QA pass as Windows.

### Development

```powershell
# Windows x64: fast watch-and-restart with dev_state save/restore and lld-link relinking
powershell -ExecutionPolicy Bypass -File scripts/dev-hot.ps1

# Other platforms / plain CLI
rune dev
cargo test --locked
cargo run -- --snap target/slktr.png --size 1600x960 --scale 1
```

`scripts/dev-hot.ps1` runs Rune's watch-and-restart dev loop. Windows builds use rustup's
bundled `rust-lld` in `lld-link` mode through `.cargo/config.toml` and
`scripts/lld-link.cmd`, with incremental debug builds tuned for fast UI relinks. Edits under
`src/ui/` trigger a clean incremental rebuild and relaunch while Rune's `dev_state` handoff
saves and restores UI/preset state automatically. In-place patching remains available with
`scripts/dev-hot.ps1 -Hot` (behind the development-only `hot` Cargo feature, rejected in
release builds), but requires a patched/newer Dioxus CLI via `RUNE_DX`/`RUNE_DX_UNPINNED=1`:
stock `dx` 0.7.10 has a Windows patch-stub bug that clobbers `__chkstk`.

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

### MIDI parameter reference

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
| 205 | `deck_a_sync` | Deck A tempo/phase sync to master clock |
| 206 | `deck_b_sync` | Deck B tempo/phase sync to master clock |
| 207 | `deck_a_master` | Deck A master clock |
| 208 | `deck_b_master` | Deck B master clock |
| 209 | `deck_a_key_lock` | Deck A key-lock (preserve pitch while changing tempo) |
| 210 | `deck_b_key_lock` | Deck B key-lock (preserve pitch while changing tempo) |
| 211 | `echo_clock_sync` | Tape Echo `CLK` lock to master clock (enabling it also enables tempo sync) |

The two **FX HOLD** paddles are extra MIDI **actions**, not parameters. Deck A FX HOLD and Deck B
FX HOLD bind as momentary actions from the paddle’s MIDI Learn path: a Note On/Off or a CC
value ≥64/<64 presses and releases the hold, and the binding persists as an action in the mapping
profile. Hot-cue pads are also MIDI **actions** (one per deck and slot), not parameters. They add
no `ParamId` entries — `ParamId::COUNT` is 212 (including the sync, master, key-lock and
echo-clock controls above) and preset schema v1 is unchanged. The built-in Akai profile maps the
second pad row (pads 9–16) to notes 43–50; presets written before the 16-pad expansion load with
the second row at its defaults.

Legacy `dub_drive_*` and `tremolo_*` keys still deserialize and round-trip for old presets and
mapping profiles, but those inserts are inert and are not offered as active learn targets.

### Sample library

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
Run `python scripts/build_yard_tapes.py` to build `dist/Sound-Crate.zip` and
the offline audition page `dist/Sound-Crate.html` from the checked-in FLACs,
manifests and demo. The default page uses native audio controls for all 96 sounds.
Pass `--template PATH` to use a custom sampler page. The build requires only
Python’s standard library.

</details>

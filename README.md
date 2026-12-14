# SLKTR

**A free, open-source dub station for Windows.** Play a tune, cut the bass for a bar and send the last snare into tape echo. SLKTR gives you a sound system preamp, two decks and a sampler in one window. Start with a keyboard and headphones, or plug in a MIDI controller.

[Windows releases](https://github.com/desik/slktr/releases) · [Keyboard shortcuts](#keyboard-shortcuts) · [Sample guide](assets/presets/PADS.md) · [What’s new](CHANGELOG.md)

![SLKTR 0.1.3 with two decks, four isolator bands on each side and the Reggae kit loaded across 16 pads](docs/screenshots/slktr.png)

[One deck](docs/screenshots/one-deck.png) · [ROOTS in one deck](docs/screenshots/roots-one-deck.png) · [ROOTS in two decks](docs/screenshots/roots-slktr.png) · [Four-band isolator](docs/screenshots/isolator.png) · [Sampler](docs/screenshots/sampler.png) · [Tape echo](docs/screenshots/echo.png) · [Dub siren](docs/screenshots/siren.png)

## Get started on Windows

1. Under **Assets** on the [releases page](https://github.com/desik/slktr/releases), choose the ZIP ending in `win-x64.zip`.
2. Extract the whole folder. Keep **Library** next to **slktr.exe** so the sample kits load. The kit guides and credits are also in **Library**.
3. Open **slktr.exe**. Check **OUT** at the top, turn your speakers down and press **Space**. Deck A comes with a demo riddim.

The portable build is tested on Windows 11 x64. It’s unsigned and needs no installer. macOS and Linux users can build from source using the instructions at the bottom.

## Try your first dub

- **Make some space.** Hold **X** to take the bass out of Deck A. Release it on the first beat of the next bar. Try **Z** and **X** together to cut the sub too.
- **Catch a snare.** Tap **B** in time with the tune, choose **SYNC** on Tape Echo, then hold **D** just for the snare hit. Let go and listen to the repeats.
- **Answer the echo.** Choose **Reggae** in the sample player and tap **R** for melodica. Hold **S** for a short burst of dub siren.
- **Play it back.** Press **M** to start and stop recording the master. Each take is a stereo WAV of up to three minutes.

## Bring your own music

**One deck or two.** Drag a track onto Deck A or choose **LIVE** for an audio input. Use **1 DECK** for a larger preamp, or switch to **2 DECK** to mix with the crossfader. Each deck has independent sub, bass, mids and tops controls. Both feed the same tape echo and spring or room reverb.

**Build a crate.** Press **Tab**, choose **ADD FOLDER**, then use the arrow keys and **Enter** to load a track. Each deck remembers its own crate. You can play WAV, MP3, FLAC, M4A/AAC, Ogg, Opus and AIFF. Pitch changes speed and key together. For longer sets, load individual tracks.

**Cue the next tune.** Choose a second output under **PHONES OUT**, or use **Main Ch 3/4** on a four-channel interface. Press **A CUE** or **B CUE** and adjust **CUE MIX** in your headphones.

**Find your sounds.** Sound Crate includes six kits covering Reggae, Roots, Steppers, Grime, UK Garage and Wheels + FX. [Browse all 96 pads](assets/presets/PADS.md) or [check keys and tempos](assets/presets/PRESETS.md). Drop your own sound onto a pad, then use **EDIT PAD** to trim the start or loop it.

**Map a controller.** Click **MIDI LEARN**, select an on-screen control and move a knob or press a pad. Look for **MAPPED**, then turn Learn off. SLKTR remembers your bindings. For the original Numark Party Mix, export your current mapping before importing the [starter profile](mappings/numark-party-mix.json).

## Keyboard shortcuts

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

## Credits and license

SLKTR and its generated demo riddim are [MIT licensed](LICENSE). The bundled samples have [separate credits and terms](assets/presets/CREDITS.txt). The Sound Crate demo and Steppers kit include an edited excerpt of [FireAndBurn01Mushino.wav by mushino](https://freesound.org/people/mushino/sounds/399129/) under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

<details>
<summary><strong>For developers · Build, package, audio routing, MIDI and website</strong></summary>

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

The two **FX HOLD** paddles are extra MIDI **actions**, not parameters. Deck A FX HOLD and Deck B
FX HOLD bind as momentary actions from the paddle’s MIDI Learn path: a Note On/Off or a CC
value ≥64/<64 presses and releases the hold, and the binding persists as an action in the mapping
profile. They add no `ParamId` entries — `ParamId::COUNT` is 205 and preset schema v1 is
unchanged. The built-in Akai profile maps the second pad row (pads 9–16) to notes 43–50; presets
written before the 16-pad expansion load with the second row at its defaults.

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
manifests and demo. This requires only Python’s standard library.


## Website

The [Astro site](web/) uses the checked-in screenshots, 16 FLAC samples and sample credits. With Node 24 and npm installed, run the following from the repository root.

```sh
cd web
npm ci
npm run dev
npm run build
```

The static build goes to `dist/site/`. Run the Windows packaging script before building the site to include the matching ZIP and checksum. Without the package, the page shows a release notice instead of a download. Set `SITE_PREVIEW=1` to omit downloads even when a package exists. The site builds without Rust or local production files.

</details>

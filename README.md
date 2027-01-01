# SLKTR

**A free, open-source DJ app and dub console.** Mix your tunes on two decks. Then dub them live: cut the bass for a bar, send the last snare into tape echo and set off the siren. SLKTR puts a four-band sound system preamp, two decks, tape echo, spring/room reverb, dub siren and a 16-pad sampler in one window—with virtual crates, BPM/key analysis, master clock sync, hot cues and MIDI Learn. Available for Windows x64, macOS (Apple Silicon) and Linux x64.

[Website](https://slktr.app) · [Merch](https://shop.slktr.app) · [Releases](https://github.com/Desik/SLKTR/releases) · [Manual](https://slktr.app/docs/) · [Keyboard shortcuts](#keyboard-shortcuts) · [Sample guide](assets/presets/PADS.md) · [What’s new](CHANGELOG.md)

<p align="center">
  <a href="https://slktr.app">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://slktr.app/slktr.png">
      <source media="(prefers-color-scheme: light)" srcset="https://slktr.app/roots-slktr.png">
      <img alt="SLKTR with two decks, dub effects and the sampler" src="https://slktr.app/roots-slktr.png" width="100%">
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

## What’s new in 0.2.5

- **Record whole sets.** A recording can be as long as your drive has room for. After a crash, SLKTR offers the audio it saved. Export it as **WAV**, **FLAC** or **MP3**, with an automatic tracklist.
- **Take your library anywhere.** Import from Rekordbox, Serato, Traktor, Engine DJ, VirtualDJ, Mixxx or Apple Music, and see what changes first. Export your crates for Rekordbox, Serato or Traktor, or copy them to a USB drive with the music.
- **SLKTR in Spanish.** Choose **ES** in **Settings > Appearance**. The new **Backup** page saves and restores your library.

> **Please read before a gig:** 0.2.5 was tested with made-up music, libraries and drives, not with real equipment yet. No export was opened in another DJ program yet. Keep a backup of your library and try your own setup first. The [changelog](CHANGELOG.md) has the details.
>
> **Upgrading?** SLKTR changes your library to a new format and saves a copy of the old one first. Version 0.2.4 cannot open the new library.
>
> **Upgrading from 0.1.7 or earlier?** The library format moved to SQLite (`library.db`). Older `crate.json` libraries are not imported, so add your folders again. The old file is left untouched.

[Read the full changelog](CHANGELOG.md).

## Documentation

Read the [SLKTR Manual](https://slktr.app/docs/) online. It has numbered pictures and a search box. Every download also has a copy that works without the internet: open **Manual.html**. We write both from the chapters in `docs/`.

- **Start here:** [Install and first mix](https://slktr.app/docs/getting-started/) · [The screen, part by part](https://slktr.app/docs/the-screen/)
- **Playing:** [Decks and mixing](https://slktr.app/docs/decks-and-mixing/) · [Library, crates and AutoDJ](https://slktr.app/docs/library-and-autodj/) · [Effects, microphone and sampler](https://slktr.app/docs/mic-effects-and-sampler/)
- **Your equipment:** [Audio setup](https://slktr.app/docs/audio-setup/) · [Timecode vinyl](https://slktr.app/docs/timecode-vinyl/) · [MIDI controllers](https://slktr.app/docs/midi-controllers/) · [Test your equipment](https://slktr.app/docs/equipment-tests/)
- **Help:** [Troubleshooting](https://slktr.app/docs/troubleshooting/) · [Keyboard and mouse](https://slktr.app/docs/keyboard-and-mouse/) · [Settings, updates and files](https://slktr.app/docs/settings-and-files/)
- **Technical:** [Signal flow](https://slktr.app/docs/signal-flow-and-fx/) · [Command line and AI assistants](https://slktr.app/docs/cli-and-mcp/) · [Translate SLKTR](https://slktr.app/docs/translations/)

## Downloads

Each [release](https://github.com/Desik/SLKTR/releases) archive bundles `slktr`, `slktr-cli`, `slktr-mcp`, `Library/` (sample kits) and the manual. On macOS, the app and `Library/` are inside `SLKTR.app`.

- **Windows (`x64`):** `SLKTR-0.2.5-windows-x64.zip`
- **macOS (`arm64`):** `SLKTR-0.2.5-macos-arm64.zip`
- **Linux (`x64`):** `SLKTR-0.2.5-linux-x64.tar.gz`

<details open>
<summary><strong>Get started on Windows</strong></summary>

1. Under **Assets** on the [releases page](https://github.com/Desik/SLKTR/releases), choose the ZIP ending in `windows-x64.zip`.
2. Extract the whole folder. Keep **Library** next to **slktr.exe** so the sample kits load. The kit guides and credits are also in **Library**. The folder also holds **slktr-cli.exe** and **slktr-mcp.exe** for [scripts](#command-line-control-slktr-cli) and [AI assistants](#ai-assistants-slktr-mcp), and **Manual.html** for offline help.
3. Open **slktr.exe**. Click **SETTINGS** (`≡`), open **Audio Routing** and check the device for your speakers. Turn your speakers down, close Settings and press **Space**. While your library is empty, Deck A starts with a demo riddim.

The portable build is tested on Windows 11 x64. It’s unsigned and needs no installer.

</details>

<details>
<summary><strong>Get started on macOS</strong></summary>

SLKTR for macOS runs on Apple Silicon with macOS 14 or later. Under **Assets** on the
[releases page](https://github.com/Desik/SLKTR/releases), choose `SLKTR-<version>-macos-arm64.zip`, extract it
and keep `SLKTR.app` intact. The bundle is ad hoc signed without Apple notarization.
`slktr-cli` and `slktr-mcp` sit next to `SLKTR.app`.

</details>

<a id="get-started-on-linux"></a>
<details>
<summary><strong>Get started on Linux</strong></summary>

SLKTR for Linux runs on x64 with Ubuntu 22.04 (glibc 2.35) or newer.

1. Under **Assets** on the [releases page](https://github.com/Desik/SLKTR/releases), choose `SLKTR-<version>-linux-x64.tar.gz`.
2. Extract it, then open the extracted folder in a terminal. Keep **Library** next to **slktr** so the sample kits load.

   ```sh
   tar -xzf SLKTR-<version>-linux-x64.tar.gz
   ```

3. Run `./slktr`.

With SLKTR open, `./slktr-cli status` in a second terminal shows the app and both decks. `./slktr-mcp` is for [AI assistants](#ai-assistants-slktr-mcp): your MCP client starts it and talks to it over stdio.

Your system needs:

- ALSA (`libasound2`). On PipeWire or PulseAudio, SLKTR plays through `libpulse0`; PipeWire also needs `pipewire-pulse`. SLKTR starts silently if no sound device is present.
- A Vulkan driver, such as `mesa-vulkan-drivers`.
- The usual Wayland or X11 libraries, which desktop systems already have.
- A desktop portal (`xdg-desktop-portal` and the one for your desktop) for file dialogs.
- `zenity` or `kdialog` for message dialogs.

</details>

## Try your first dub

- **Make some space.** Hold **X** to take the bass out of Deck A. Release it on the first beat of the next bar. Try **Z** and **X** together to cut the sub too.
- **Catch a snare.** Tap **B** in time with the tune, choose **SYNC** on Tape Echo, then hold **D** just for the snare hit. Let go and listen to the repeats.
- **Answer the echo.** Choose **Reggae** in the sample player and tap **R** for melodica. Hold **S** for a short burst of dub siren.
- **Play it back.** Press **M**, or use **REC** in the bottom bar, to start and stop recording the master. A take can be as long as your drive has room for. Export it as one continuous WAV, FLAC or MP3, with a tracklist.

<details>
<summary><strong>Bring your own music · Decks, crates, analysis, sync, cues and MIDI</strong></summary>

**One deck or two.** Drag a track onto Deck A or choose **LIVE** for an audio input. Use **1 DECK** for a larger preamp, or switch to **2 DECK** to mix with the crossfader. Each deck has independent sub, bass, mids and tops controls. Both feed the same tape echo and spring or room reverb.

**Build a crate.** Open the library, add a folder and choose a track to load onto either deck. You can play WAV, MP3, FLAC, M4A/AAC, Ogg, Opus and AIFF. Pitch changes speed and key together unless **KEY** (key-lock) is enabled. For longer sets, load individual tracks.

**Sort by riddim.** Right-click a track and choose **Edit Tags / Riddim...** to set its genre, riddim and tags. A Smart Crate then gathers every track that matches your BPM, key, genre, riddim or tag rules.

**Import, analyze and harmonize.** Use **IMPORT** in the library to bring in crates and playlists from Rekordbox, Serato, Traktor, Engine DJ, VirtualDJ, Mixxx, Apple Music, Rekordbox USB drives or M3U8 files. You see what changes first. You can also export your crates for Rekordbox, Serato, Traktor or as M3U8, or copy them to a USB drive. Embedded tags and background analysis fill in BPM, key and beat grids, cached once per file and shared across both decks. **ANALYZE**/**CANCEL** runs bulk analysis and **RELINK** finds music files that you moved. Search by title, artist, filename, folder or playlist; filter by compatible key or the `±6%` half/double-time BPM window; sort by BPM or Camelot key; and watch the key dots highlight exact, relative and adjacent matches against the master deck.

**Check and protect your library.** **SETTINGS → Library** has a health scan for missing or unreadable files, identical files, broken entries and stale artwork. It also has **SMART RELINK** with a review before paths change, **MERGE DUPLICATES** and an optional **DEEP AUDIO AUDIT**. The **Backup** page saves your library and settings as a ZIP archive or folder, lists your newest backups, restores one after a review, and sets how many automatic backups SLKTR keeps. Play history is saved with your library, and **MIRROR** keeps tracks that you played.

**Lock the clock and edit cues.** Choose **MASTER** on a deck, then **SYNC** the other deck to match tempo and beat phase; **KEY** keeps pitch steady while speed changes, and Tape Echo **CLK** locks repeats to the master clock. Each deck has four hot-cue pads. Hold `Shift` and click **Q** to set the first beat of the bar. You also get beat-grid ticks, downbeat markers, hot-cue flags and the live phase-lock indicator.

**Cue the next tune.** Open **SETTINGS → Audio Routing**, choose a second device for **Cue / Phones**, or channels 3/4 on a four-channel interface, and click **APPLY**. You can set a **Booth** output there too. Press **A CUE** or **B CUE** and adjust **CUE MIX** in your headphones.

**Find your sounds.** Sound Crate includes six kits covering Reggae, Roots, Steppers, Grime, UK Garage and Wheels + FX. [Browse all 96 pads](assets/presets/PADS.md) or [check keys and tempos](assets/presets/PRESETS.md). Drop your own sound onto a pad, then use **EDIT PAD** to trim the start or loop it.

**Map a controller.** Click **MIDI**, select an on-screen control and move a knob or press a pad. Look for **MAPPED**, then turn Learn off. SLKTR remembers your bindings. **SETTINGS → MIDI** has the controller presets, your own named setups and a live check of what each control sends.

</details>

<a id="keyboard-shortcuts"></a>
<details>
<summary><strong>Keyboard shortcuts · Deck A, Deck B and shared controls</strong></summary>

| Action | Deck A | Deck B |
| --- | --- | --- |
| Play or pause | `Space` | `K` |
| Toggle sub, bass, mids or tops | `1 2 3 4` | `5 6 7 8` |
| Cut a band while held | `Z X C V` | `Shift` + `Z X C V` |
| Set cue / jump to cue | `A` / `G` | `H` / `J` |
| Repeat the whole track | `L` | `O` |
| Beat jump back / forward | `Ctrl`/`Cmd` + `←` / `→` | `Ctrl`/`Cmd` + `Shift` + `←` / `→` |
| Instant Double onto the other deck | `Alt` + `→` | `Alt` + `←` |
| Nudge slower / faster | `[` / `]` | `-` / `=` |
| Backspin | `P` | `Shift` + `P` |

| Shared controls | Keys |
| --- | --- |
| Echo / reverb punch | `D` / `F` |
| Tap tempo / hold siren | `B` / `S` |
| Pads 1–8 / 9–16 | `Q W E R T Y U I` / hold `Shift` for row two |
| Record / add a marker | `M` / `Shift` + `M` |
| Open crate | `Tab` |
| Switch deck layout / cycle skins | `\` / `/` |
| Global stop / panic | `Shift` + `Backspace` |
| Open or close Settings | `Ctrl`/`Cmd` + `,` |

These are the keys SLKTR starts with. Change them in **SETTINGS → Keybinds**.

</details>

## Automation, CLI & MCP

`slktr-cli` and `slktr-mcp` ship alongside the app for scripting and AI control.

<a id="command-line-control-slktr-cli"></a>
<details>
<summary><strong>Command line control · slktr-cli</strong></summary>

`slktr-cli` sits in the same download as the app. Deck, Mic, FX, audio, DVS, MIDI, recording, settings and update commands need SLKTR to be open; library and USB commands work either way. In PowerShell, from the extracted folder (on macOS and Linux, write `./slktr-cli`):

```powershell
.\slktr-cli ping                      # is SLKTR running?
.\slktr-cli status                    # the app and both decks
.\slktr-cli settings status           # tooltip mode, language and isolator mode
.\slktr-cli settings set --tooltip-mode simple --locale es
.\slktr-cli update --check            # check for a newer release now

.\slktr-cli library scan "D:\Music"
.\slktr-cli library analyze           # new and changed tracks
.\slktr-cli library search stalag --bpm-min 70 --bpm-max 80
.\slktr-cli library tag "D:\Music\tune.flac" --riddim "Stalag" --add-tag steppers
.\slktr-cli library health            # missing files, duplicates and broken entries
.\slktr-cli library backup "D:\Backups" --zip
.\slktr-cli library import "D:\Music\rekordbox.xml" --dry-run
.\slktr-cli usb export E:\ --crate "Roots" --rekordbox

.\slktr-cli deck load a "D:\Music\tune.flac"    # loads paused; waits for decode
.\slktr-cli deck play a
.\slktr-cli deck jump a -4            # four beats back

.\slktr-cli mic status
.\slktr-cli mic set --enabled true --talkover true --echo-send 0.35
.\slktr-cli fx status
.\slktr-cli fx set --echo-ping-pong true --echo-to-reverb 0.3 --return-hpf 90

.\slktr-cli audio devices
.\slktr-cli audio set --master 1/2 --cue 3/4 --booth 5/6
.\slktr-cli dvs status
.\slktr-cli dvs set a --lead-in-offset 12.5
.\slktr-cli dvs calibrate a
.\slktr-cli midi preset list
.\slktr-cli midi learn start param:deck_a_pitch

.\slktr-cli record start
.\slktr-cli record marker "Side B"    # mark this moment
.\slktr-cli record status
.\slktr-cli record stop               # then export or delete it in SLKTR
.\slktr-cli test                      # guided check of your own equipment
```

`deck load` waits for decoding to finish and reports decode failures directly without replacing the active track. Add `--json` to any command for machine-readable output. See [Command Line and AI Assistants](https://slktr.app/docs/cli-and-mcp/) or run `slktr-cli --help` for all commands, including pause, cue, Instant Double (`deck double a`), Mic, FX, audio, DVS, MIDI, recording, settings, updates, library health, backup, import and export, USB export, crates and Smart Crates.

| Exit code | Meaning |
| --- | --- |
| `0` | Success |
| `1` | File, library, analysis or connection error |
| `2` | Wrong arguments or connection settings |
| `3` | SLKTR is not running, or is still starting |
| `4` | SLKTR refused the command, timed out, was busy or rejected the token |

The built-in demo riddim is not a library file, so status shows its title with `path_key: null`.

</details>

<a id="ai-assistants-slktr-mcp"></a>
<details>
<summary><strong>AI assistants · slktr-mcp</strong></summary>

`slktr-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server. Your MCP client starts it for you; there is nothing to run by hand. Add this to the client’s MCP settings, using the folder you extracted SLKTR into.

Windows:

```json
{
  "mcpServers": {
    "slktr": {
      "command": "C:\\Tools\\SLKTR\\slktr-mcp.exe"
    }
  }
}
```

macOS:

```json
{
  "mcpServers": {
    "slktr": {
      "command": "/Users/YOUR_NAME/Applications/SLKTR/slktr-mcp"
    }
  }
}
```

Linux:

```json
{
  "mcpServers": {
    "slktr": {
      "command": "/home/YOUR_NAME/SLKTR/slktr-mcp"
    }
  }
}
```

The assistant can read both decks, load, play, pause, cue, beat jump and Instant Double; read and control the Mic Channel, Sound System FX Rack, audio routing, DVS timecode settings (including Sticker Lock), MIDI ports, mappings and presets, tooltip detail, app language and isolator mode; start, stop, mark and check a recording; check for updates; scan, analyze, search, tag, check, back up and restore your library; copy crates to a USB drive, import from and export to other DJ programs; and read crates and create or change Smart Crates. Deck, Mic, FX, audio, DVS, MIDI, recording, app settings and update tools need SLKTR to be open. Library tools work without it. See [Command Line and AI Assistants](https://slktr.app/docs/cli-and-mcp/) for all 58 tools and 3 resources.

It comes with some safeguards:

- Each tool says whether it only reads or can overwrite your work, so your client can ask before it acts.
- Analysis leaves finished tracks alone unless asked to redo named ones. It cannot redo the whole library, which would replace beat grids you corrected.
- Misspelled or unknown arguments are refused, and long result lists are capped.
- SLKTR refuses to load onto a playing deck or change a **LIVE** deck.
- SLKTR refuses audio routing changes that would interrupt a playing deck, unless the assistant sends `force: true`.
- App setting changes through `slktr_app_set` need at least one of `tooltip_mode`, `locale` and `isolator_mode`, and save to `settings.json` at once.
- Recording tools never delete a recording, never save one and never record over one that waits.
- Updates only show status or start a background check. Neither tool downloads or installs anything.

An assistant with these tools can still start and stop audio, so think twice before connecting one during a live set.

</details>

<details>
<summary><strong>Network access · TCP and tokens</strong></summary>

By default, `slktr-cli` and `slktr-mcp` talk to SLKTR over a local connection for your user account, and no network port is open. To use TCP instead (from WSL2 or another machine), set `SLKTR_IPC_TCP` to `ip:port` and `SLKTR_IPC_TOKEN` to a long secret for **both** SLKTR and the tool before starting them. A token is required for any address other than this computer’s own (`127.0.0.1` or `::1`).

> **Warning:** TCP traffic is not encrypted. Anyone who can watch the network can read the token and control your decks. Use it only on a network you trust, and never expose the port to the internet.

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

This builds three programs in `target/release/`: `slktr`, `slktr-cli` and `slktr-mcp`
(with `.exe` on Windows). Run the app directly, or:

```sh
cargo run -p slktr --release --locked
cargo run -p slktr --release --locked -- --autoplay
```

The workspace has seven crates in `crates/`:

| Crate | Contents |
| --- | --- |
| `slktr-core` | Library and its database, analysis, importers, MIDI and audio DSP |
| `slktr-ipc` | Protocol, server and client for the local and TCP connection |
| `slktr-ui` | Shared UI controls and skins: buttons, knobs, faders, meters, waveforms, popovers and scroll bars |
| `slktr-hwtest` | The guided equipment tests, their measurements and reports, used by the command line tool and the MCP server |
| `slktr-app` | The desktop app (`slktr`) |
| `slktr-cli` | The command line tool |
| `slktr-mcp` | The MCP server |

### Cargo features

The `slktr` package has two features for ASIO:

- `asio-new` is on by default. It builds the built-in ASIO backend for Windows and needs no extra tools. It has no effect on macOS or Linux.
- `asio` is opt-in. It builds the classic ASIO backend and needs LLVM/Clang and the Steinberg ASIO SDK.

WASAPI stays the default output on Windows in the default build. To compile the classic backend too, run `scripts/verify.ps1 -AsioLegacy` or `scripts/build-release.ps1 -AsioLegacy`.

### UI gallery

`slktr-ui` has a standalone gallery with four tabs: **CONTROLS**, **WAVEFORMS**, **MODULES** and **MORPH / GRID**. It shows every control, complete modules and responsive layouts in all four skins without building the audio engine, library or MIDI code:

```sh
cargo run -p slktr-ui --example gallery
```

On Windows, `scripts/dev-gallery.ps1` watches the crate and restarts the gallery when a file changes:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/dev-gallery.ps1
# Render one picture and stop:
powershell -ExecutionPolicy Bypass -File scripts/dev-gallery.ps1 -Snap gallery.png -Tree gallery.json -Size 1360x720 -Scale 1 -At 0.5 -Once
```

Set `SLKTR_GALLERY_THEME` to `matte`, `reggae`, `preamp` or `roots` to choose a skin, and `SLKTR_GALLERY_TAB` to `waveforms`, `modules` or `morph` to open that tab.

### Windows

Install Rust, the **MSVC** C++ build tools, and a recent Windows SDK (the resource compiler embeds
the application icon and version metadata). Visual Studio Build Tools with the "Desktop development
with C++" workload is sufficient. SLKTR is currently QA'd on Windows 11.

### Portable Windows package

`scripts/package-release.ps1` builds a self-contained portable zip for Windows x64:

```powershell
.\scripts\package-release.ps1
```

The script reads the version from `Cargo.toml`, runs `cargo build --release --locked --workspace`,
builds `Manual.html` from `docs/` (needs Python 3), checks the app’s `ProductName` and `ProductVersion` metadata and the version reported by
`slktr-cli` and `slktr-mcp`, stages the three programs, documentation,
one combined `LICENSE` and six sample presets in a temporary folder, then runs a headless
`--snap` smoke test from the staged folder with an empty `APPDATA` to prove the package has no
hidden dependency on the repository root. It writes `dist/SLKTR-<version>-windows-x64.zip` and
`dist/SHA256SUMS.txt`. Pass `-SkipBuild` to reuse an existing release binary.

### macOS

Install the Xcode command-line tools:

```sh
xcode-select --install
```

Build with `cargo build --release --locked`. On Apple Silicon, run
`bash scripts/package-macos.sh` to create a macOS 14+ bundle in `dist/`.
The bundle uses an ad hoc signature and has no Apple notarization.

### Linux

To build, you need a C toolchain, `pkg-config` and the ALSA headers. To run what you build, you
also need the libraries from [Get started on Linux](#get-started-on-linux). On Ubuntu 22.04:

```sh
sudo apt install build-essential pkg-config libasound2-dev \
  libasound2 libpulse0 libvulkan1 mesa-vulkan-drivers libfontconfig1 \
  libwayland-client0 libxkbcommon0 libxkbcommon-x11-0 \
  libx11-6 libx11-xcb1 libxcursor1 libxi6
```

On Ubuntu 24.04, the `libasound2` package is named `libasound2t64`.

Then build with `cargo build --release --locked`. On x86_64, `bash scripts/package-linux.sh`
creates `SLKTR-<version>-linux-x64.tar.gz` and `SHA256SUMS-linux-x64.txt` in `dist/`. The
script also needs `python3` and `binutils`. It runs a headless smoke test when a Vulkan driver is
available (`--skip-smoke` turns it off). It stops if a program needs a newer glibc than 2.35. To
package for your own use on a newer distribution, set `SLKTR_MAX_GLIBC`, for example
`SLKTR_MAX_GLIBC=2.39`.

### Development

```powershell
# Windows x64: fast watch-and-restart with dev_state save/restore and lld-link relinking
powershell -ExecutionPolicy Bypass -File scripts/dev-hot.ps1

# Windows x64: tests, format check, clippy and build (at most 8 tests at once)
powershell -ExecutionPolicy Bypass -File scripts/verify.ps1

# Other platforms / plain CLI
rune dev
cargo test --workspace --locked
cargo run -p slktr -- --snap target/slktr.png --size 1600x960 --scale 1
```

On a Windows desktop, run tests through `scripts/verify.ps1`, not plain `cargo test`. Many tests start a full audio engine, and plain `cargo test` runs one per CPU thread, which can make the desktop unresponsive. The script runs at most 4 tests at once, uses below-normal priority and half the processor on Windows, checks that the gallery example compiles, runs `cargo fmt --check` and clippy, and builds the app (`-Release` for a release build; `-AsioLegacy` to also compile the classic ASIO backend).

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
Deck A/B source (FILE or LIVE) ─► trim (GAIN) ─► 4-way LR4 isolator ─► band gain/kill
    ├─ per-deck cue tap (post-isolator, before the channel fader, crossfader and FX gate)
    ├─ FX ON  ─► dry + post-isolator echo/reverb sends ─► channel fader ─► crossfader ─► music sum
    └─ FX OFF ─► clean dry bypass ─► channel fader ─► crossfader (deck stays audible; no sends or punch)

music sum + punch taps + siren dry + sample pads
    ─► dub filter (music-only or master) ─► Color Filter (processed path only)
    ─► sum with the FX-OFF clean bypass
    ─► Bus Glue ─► master gain ─► limiter
    ─┬─► recorder (stereo master)
     └─► output matrix ─► Master, Cue and Booth channel pairs (or split-mono monitor)

per-deck sends ─► tape echo / spring-room returns ─► back into the music/master sum
```

The engine reads parameters from atomics once per render block. The decoded deck tracks and sample
bank are swapped with `arc-swap`, so loading a file never locks the audio callback. The callback takes
one uncontended mutex around the DSP state (Rune's `on_render` callback is an `Fn`) and uses
lock-free rings for the recording tap; there is no per-sample heap allocation.

## MIDI

The default map is an 8-fader + master layout: faders 1–4 are Deck A bands, 5–8 are Deck B bands
and fader 9 is master, with crossfader, deck sends and effect controls on the knobs. The status
line in the footer shows the connected port. SLKTR reconnects a controller when you plug it back in. **SETTINGS → MIDI** chooses the input and output ports and turns LED feedback on or off.

Click **MIDI** in the top bar (or press `F6`) to arm MIDI learn. The MIDI Learn row then appears at
the bottom of the window, left of **REC**. Click a control, then move a controller or
send a Note On; the next message is bound to that parameter or momentary action. Backspace/Delete
or the learn row’s **CLEAR** removes the armed target’s bindings. Mappings auto-save to the platform config directory
(`SLKTR/mapping.json` on Windows, `slktr/mapping.json` under the XDG config directory on
Linux, and `Application Support/SLKTR/mapping.json` on macOS). The learn row’s controller preset is a list, and its buttons are **Default**, **Save**, **Load**, **Export** and **Import**: restore the built-in map, save or load the mapping file, and export or import JSON. While Learn is on, the selected control stays
highlighted and the footer shows **WAITING** until a CC or Note On arrives, then **MAPPED** with
its channel and message number. Click the control again to remap it, or click away to clear the
selection.

Learned bindings include the MIDI channel (1–16). Mapping schema 3 adds 14-bit controls, relative
encoders, soft takeover and LED rules. Since 0.2.2, a file that was saved before the volume faders existed is updated when it loads: controls on `deck_gain` move to `deck_a_fader` and `deck_b_fader`, and endless encoders stay on the trim. Schema 1 and 2 profiles still load; entries without a channel match every channel. Relearn both sides of a dual-deck
controller if an older mapping combined them.

### MIDI parameter reference

| Index | Key | Control |
| --- | --- | --- |
| 139 | `color_filter_enabled` | Color Filter ON/OFF |
| 140 | `color_filter_sweep` | Color Filter SWEEP (bipolar LP/HP) |
| 141 | `color_filter_resonance` | Color Filter RES |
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
| 216–226 | `mic_*` | Mic Channel: enable, gain, HPF, low/high EQ, mute, talkover enable/depth/threshold, echo/reverb sends |
| 227–233 | `echo_ping_pong`, `echo_saturation`, `echo_to_reverb_send`, `reverb_pre_delay`, `fx_return_*` | Sound System FX Rack controls and master wet return bus |
| 234–235 | `deck_a_fader`, `deck_b_fader` | Channel faders, −∞ to 0 dB. `deck_gain` and `deck_b_gain` are the trims, −12 to +12 dB |
| 236 | `isolator_mode` | Sound System, Club or Standard. Set from the settings, not a MIDI Learn target |
| 237–239 | `crossfader_cut_in`, `vinyl_start`, `vinyl_brake` | Crossfader cut-in lag (0–25%) and vinyl start/brake ramp times (ms). Set from the settings, not MIDI Learn targets |
| 240 | `filter_drive` | Dub Filter DRIVE (0–100%) |
| 241 | `filter_lfo_rate` | Dub Filter RATE (0.05–12 Hz, or a beat length with SYNC) |
| 242 | `filter_lfo_depth` | Dub Filter DEPTH (0–100%) |
| 243 | `filter_mix` | Dub Filter MIX (0–100%) |
| 244 | `filter_lfo_sync` | Dub Filter SYNC ON/OFF |
| 245 | `filter_lfo_wave` | Dub Filter LFO wave (SINE / TRI / SAW / SQR) |
| 246 | `echo_time_mode` | Tape Echo time-change mode (`TAPE` varispeed glide / `CLEAN` dual-tap crossfade) |
| 247 | `mic_pitch` | Mic Voice FX pitch shift (`-12.0..=12.0` semitones, `0.0` exact dry bypass) |
| 248 | `mic_voice_filter` | Mic Voice FX megaphone/radio band-pass + analog drive mix (`0.0..=1.0`) |

The two **FX HOLD** paddles and **Mic Push-to-Talk (`MicPtt`)** are extra MIDI **actions**, not parameters. Deck A FX HOLD, Deck B
FX HOLD, and Mic `PTT` bind as momentary actions from their MIDI Learn path: a Note On/Off or a CC
value ≥64/<64 presses and releases the hold, and the binding persists as an action in the mapping
profile. Hot-cue pads, DVS modes (`dvs_mode`) and **Global Stop / Panic** (`global_stop`) are also MIDI **actions**, not parameters. They add
no `ParamId` entries — `ParamId::COUNT` is 249 (including the sync, master, key-lock, echo-clock,
Mic channel, Sound System FX Rack, and deck/mixer feel controls) and preset schema v1 is unchanged. The built-in Akai profile maps the
second pad row (pads 9–16) to notes 43–50; presets written before the 16-pad expansion load with
the second row at its defaults.

Legacy `dub_drive_*` and `tremolo_*` keys still deserialize and round-trip for old presets and
mapping profiles, but those inserts are inert and are not offered as active learn targets.

### Sample library

Keep `Library` beside `slktr.exe` (`slktr` on Linux). Each folder under `Library/Presets` contains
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

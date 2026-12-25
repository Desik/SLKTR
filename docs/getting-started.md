---
title: Getting Started
description: Install SLKTR, set up audio outputs, LIVE deck inputs and the Mic channel, load tracks, and run your first dub mix.
order: 1
---

# Getting Started

SLKTR is a free, open-source DJ app and dub console. Each release download bundles three programs and the sample library:

- **`slktr`** — the desktop app
- **`slktr-cli`** — command-line control and library tools
- **`slktr-mcp`** — Model Context Protocol server for AI assistants
- **`Library/`** — six bundled sample kits (96 stereo 24-bit/48 kHz FLAC pads)

## Install and launch

Download the archive for your platform from the [GitHub Releases](https://github.com/Desik/SLKTR/releases) page:

- **Windows (x64):** `SLKTR-0.2.0-windows-x64.zip`
  1. Extract the full ZIP folder. Keep `Library/` next to `slktr.exe` so the sample kits load.
  2. Double-click `slktr.exe`. The portable build needs no installer.
- **macOS (Apple Silicon, macOS 14+):** `SLKTR-0.2.0-macos-arm64.zip`
  1. Extract the ZIP and keep `SLKTR.app` intact (`Library/` is bundled inside `SLKTR.app`).
  2. `slktr-cli` and `slktr-mcp` sit next to `SLKTR.app`.
- **Linux (x64, Ubuntu 22.04 / glibc 2.35+):** `SLKTR-0.2.0-linux-x64.tar.gz`
  1. Extract the archive with `tar -xzf SLKTR-0.2.0-linux-x64.tar.gz`. Keep `Library/` next to `slktr`.
  2. Run `./slktr`.
  3. System packages required: ALSA (`libasound2` or `libasound2t64`), PulseAudio/PipeWire client (`libpulse0`, plus `pipewire-pulse` on PipeWire), a Vulkan driver (such as `mesa-vulkan-drivers`), standard Wayland/X11 desktop libraries, `xdg-desktop-portal` for file dialogs, and `zenity` or `kdialog` for message dialogs.

If no sound device is available, SLKTR starts silently so you can still organize crates and inspect settings.

## Audio output and headphone cueing

1. Open **OUT** in the top bar and pick your main stereo output device.
2. Turn your speakers down before pressing **Space** to audition the built-in demo riddim on Deck A.
3. For headphone cueing, choose a second output under **PHONES OUT**, or select **Main Ch 3/4** on a four-channel audio interface.
4. Press **A CUE** or **B CUE** and blend cue vs. master with **CUE MIX** and **PHONES**.

## LIVE deck inputs and the Mic channel

SLKTR manages three independent audio capture slots: **Deck A LIVE**, **Deck B LIVE**, and the **Mic Channel**.

- **LIVE decks:** Switch Deck A or Deck B from **FILE** to **LIVE** to route a turntable, drum machine, or virtual audio bus into that deck's 4-band isolator and FX sends. Use the **ON/OFF** switch and **MUTE** toggle on the LIVE strip.
- **Mic Channel:** Click **MIC** in the top bar to open the dedicated Mic preamp strip. Pick your microphone device (saved automatically in `settings.json`), turn **Enable** on, and set preamp **GAIN** and **HPF**.
- **Stream isolation:** Changing or rescanning the Mic device—or losing a USB microphone—never interrupts Deck A or Deck B LIVE audio. If you pick the same audio interface for both a LIVE deck and the Mic, SLKTR shares one hardware stream cleanly without opening the device twice.

## Load music and build crates

1. Press **Tab** (or click **LIBRARY**) to open the library browser.
2. Add a music folder, or click **IMPORT** to bring in Rekordbox XML, Serato `.crate` files, or M3U/M3U8 playlists.
3. Supported audio formats: **WAV, MP3, FLAC, M4A/AAC, Ogg, Opus, and AIFF**.
4. Drag a track onto Deck A, Deck B, or **QUEUE**, or double-click a track to load it paused onto an empty or paused file deck.
5. Click **ANALYZE** to detect BPM, musical key, and beat grids in the background. Right-click any track and choose **Edit Tags / Riddim...** to tag genre, riddim, and custom tags for Smart Crates.

> **Upgrading from 0.1.7 or earlier:** SLKTR stores its library in SQLite (`library.db`). Older `crate.json` libraries are not imported automatically; add your music folders again. Your old `crate.json` is left untouched.

## Basic dub workflow

1. **Choose a layout:** Press `\` to switch between **1 DECK** (full-width preamp) and **2 DECK** (dual decks with crossfader).
2. **Cut a band:** Hold **X** to kill Deck A bass for a bar, then release on beat 1. Hold **Z** and **X** together to drop sub and bass.
3. **Throw a snare into echo:** Tap **B** in time (or lock Tape Echo **CLK** to the master deck), enable **SYNC**, and hold **D** on the snare hit.
4. **Layer sampler and siren:** Pick a kit in the 16-pad sampler and tap **Q–I** (or **Shift + Q–I** for pads 9–16). Hold **S** for the dub siren.
5. **Talk over the mix:** Open **MIC**, enable **TALKOVER**, and hold **PTT** (or unmute) to duck the music cleanly while your voice rides above the filters.
6. **Record a take:** Press **M** or click **REC** in the bottom bar to capture a stereo WAV of the master output (up to three minutes per take).

## Tooltips

Hover over any button, knob, or fader for a moment (400 ms) to see what it does and its keyboard shortcut. Tooltips dismiss immediately as soon as you click, drag, scroll, or press a key so they never block your view while mixing.

Open the top-left menu (`☰`) and use **TOOLTIPS** under **GENERAL** to switch modes (saved in `settings.json`):

- **DETAILED** (default) — control name, one-sentence explanation, and shortcut badge.
- **SIMPLE** — control name and shortcut badge only.
- **OFF** — no hover tooltips.

Hardware faceplate labels (`CUE`, `THRU`, `ISO`, `HPF`, `PP`, `ABS`, `REL`, and so on) stay in universal English.

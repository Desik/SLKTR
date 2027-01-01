---
title: Install and First Mix
description: Install SLKTR on Windows, macOS or Linux, check your sound, add music and play your first mix and dub.
order: 1
---

# Install and First Mix

This chapter takes you from the download to your first mix. SLKTR is free, and you do not need an account.

## Install

Download SLKTR from [slktr.app](https://slktr.app) or the [releases page](https://github.com/Desik/SLKTR/releases).

### Windows

You need a 64-bit computer. We test on Windows 11.

1. Right-click the ZIP file and choose **Extract All**.
2. Open the new folder and double-click `slktr.exe`.
3. If Windows shows a warning, choose **More info**, then **Run anyway**. SLKTR is not signed yet.

Keep the `Library` folder beside `slktr.exe`. It holds the sample kits.

### macOS

You need a Mac with Apple Silicon (M1 or later) and macOS 14 or later.

1. Open the ZIP file.
2. Move `SLKTR.app` to your **Applications** folder and open it.
3. If macOS blocks it, open **System Settings**, then **Privacy & Security**. Scroll down and choose **Open Anyway**.

### Linux

You need a 64-bit system such as Ubuntu 22.04 or later.

1. Extract the file and run SLKTR. Replace `<version>` with the version you downloaded:

   ```sh
   tar -xzf SLKTR-<version>-linux-x64.tar.gz
   ./slktr
   ```

2. If it does not start, install these packages with your package manager:

   - **Sound:** `libasound2` (or `libasound2t64`) and `libpulse0`. PipeWire also needs `pipewire-pulse`.
   - **Graphics:** a Vulkan driver, such as `mesa-vulkan-drivers`.
   - **File windows:** `xdg-desktop-portal`, and `zenity` or `kdialog`.

Keep the `Library` folder beside `slktr`.

On all three systems, SLKTR starts in English. To use Spanish, open **SETTINGS** (`≡`), choose **Appearance** and click **ES**. The whole app changes at once.

## Check your sound

1. Turn your speakers down.
2. Click **SETTINGS** (`≡`) at the top left and choose **Audio Routing**. Under **Audio Backend & Device**, choose your speakers and click **APPLY**. Press `Esc` to close Settings.
3. Press `Space`. A demo tune plays on Deck A.
4. Turn your speakers up slowly. Press `Space` again to stop.

No sound? See [Troubleshooting](troubleshooting.md#no-sound).

## Add your music

1. Press `Tab` if the library is closed.
2. Click **+ FOLDER** and choose a folder with music. You can also drop the folder on the library.
3. Click **ANALYZE**. SLKTR finds the tempo and key of each track. You can carry on while it works.

SLKTR does not move or change your files. If you use Rekordbox, Serato, Traktor, Engine DJ, VirtualDJ, Mixxx, Apple Music or playlists, you can [bring your crates](library-and-autodj.md#bring-your-crates-from-another-app). SLKTR shows what will change first.

## Play your first mix

Tracks load paused. Start them with **PLAY**, `Space` on Deck A or `K` on Deck B.

1. Double-click a track. It loads on an empty deck.
2. Double-click another one. It loads on the other deck.
3. Click **A** beside the crossfader, then press `Space` to play Deck A.
4. Press **MASTER** on Deck A and **SYNC** on Deck B. The second track now has the same tempo.
5. Near the end of the first track, press `K` to play Deck B.
6. Slide the crossfader slowly to **B**.
7. Press `Space` to stop Deck A.

That is a mix. To make it cleaner, take the bass out of Deck B with `5` and `6` before you start it. Then swap: press `1` and `2` to cut the bass on Deck A, and `5` and `6` to bring it back on Deck B.

> **Want SLKTR to do it?** Press the arrow button at the top of the playing deck. See [Mix with one button](decks-and-mixing.md#with-one-button).

## Try your first dub

Play one tune and work the controls:

1. **Make space.** Hold `X` to take out the bass. Let go on the first beat of the next bar.
2. **Catch a snare.** Tap `B` in time with the tune and turn on **SYNC** in **TAPE ECHO**. Then hold `D` just for the snare.
3. **Answer the echo.** Choose the **REGGAE** kit in the sample player and press `R` for a melodica.
4. **Sound the siren.** Hold `S`.
5. **Keep it.** Press `M` to start recording, and `M` again to stop. Then click **SAVE** and **EXPORT**. A recording has no time limit; it runs until you stop it or the drive is almost full.

If the echo gets out of hand, press **FX KILL**.

## Where to go next

- [The Screen, Part by Part](the-screen.md) shows what every control does.
- [Decks and Mixing](decks-and-mixing.md) covers cues, loops and headphones.
- [Audio Setup](audio-setup.md) helps with interfaces and headphones.
- [Keyboard and Mouse](keyboard-and-mouse.md) lists every shortcut.
- [Test Your Equipment](equipment-tests.md) checks your interface, headphones, controller and turntables.

For the whole manual on your computer, open Settings, choose **About** and click **Manual ↗**. SLKTR opens `Manual.html`. If that file is missing, it opens the online manual.

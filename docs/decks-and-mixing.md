---
title: Decks and Mixing
description: Load tracks, match their speed, set cues and loops, mix with the crossfader and listen ahead in your headphones.
order: 3
---

# Decks and Mixing

This chapter covers the two decks and how to mix from one to the other. To find a control, see [the numbered picture of a deck](the-screen.md#a-deck).

## Load a track

| What you do | What happens |
| --- | --- |
| Double-click a track in the library | It loads on an empty deck, or on a paused one if both hold a track. |
| Drag a track from the library or queue to a deck | It loads on that deck. |
| Click **A** or **B** beside a track | It loads on that deck. |
| Select a track and press `Enter` | It loads on the deck shown in the **ENTER** heading of the library. With two decks on screen, click the heading to change the deck. |
| Drop a file from your computer onto a deck | It loads on that deck. SLKTR also adds it to your library. |

The track always waits until you press **PLAY**. Only **PREV** and **NEXT** on a deck, and AutoDJ, start a track for you. If you pick another track while one is still loading, the newest one loads.

If the deck is already playing, or it is on **LIVE** and on, SLKTR asks before it replaces the track. If you confirm, the deck stops and the new track waits. On a **LIVE** deck, it also switches to **FILE**.

You can play WAV, MP3, FLAC, M4A, AAC, Ogg, Opus and AIFF files. A track can be about 46 minutes long. Split longer recordings into parts.

## Play and move around

| Action | Deck A | Deck B |
| --- | --- | --- |
| Play or pause | `Space` | `K` |
| Go back or forward 5 seconds | `←` / `→` | `Shift` + `←` / `→` |
| Jump back or forward by beats | `Ctrl` + `←` / `→` | `Ctrl` + `Shift` + `←` / `→` |
| Backspin | `P` | `Shift` + `P` |

- **Waveforms:** click or drag on the whole-track waveform to move to another place.
- **Beat jump:** click the number between the two arrows to choose 4, 8 or 16 beats. The track needs a known tempo.
- **REW:** goes back to the start of the track.
- **Backspin:** spins the record backwards. Press **PLAY** to carry on.

On a Mac, use `Cmd` instead of `Ctrl`.

### Change the waveform view

Open Settings and choose [Appearance](settings-and-files.md#change-how-it-looks). There you choose **Mono** (one color) or **3-Band** (low, mid and high colors), **Smooth** or **Bars**, and the **Waveform colors**.

The first time, SLKTR shows **Mono** and **Bars**. After that, it remembers your choices. In **3-Band**, a band you cut with **KILL** or **HOLD** dims in the waveform.

## Match the speed

### Let SLKTR do it

1. Press **MASTER** on the deck that sets the speed.
2. Press **SYNC** on the other deck.

The second deck now follows the first one's tempo and beat. Sync also works with half and double time. A 70 BPM track lines up with a 140 BPM track without changing speed.

Both tracks need a tempo. SLKTR finds it when you load a track, or when you press [ANALYZE](library-and-autodj.md#analyze-your-music) in the library.

### Do it by ear

1. Listen to the next track [in your headphones](#listen-ahead-in-your-headphones).
2. Move the **PITCH** fader until both tracks have the same speed.
3. Nudge the deck to line up the beats. Hold `[` or `]` for Deck A, and `-` or `=` for Deck B.

Other ways to change the pitch:

- Click **+** or **−** for a step of 0.1%. Hold the button to keep going.
- Hold `Shift` and press **+** or **−** to nudge.
- Click **0%** for normal speed.
- Click **PITCH ±8%** to change the range to ±12%. To start every session with one range, set **Default Pitch Range** in [Decks & Mixer](#set-how-the-decks-and-mixer-feel).

Turn on **KEY** to keep the musical key the same when the speed changes.

### If the beats do not line up

SLKTR may have the first beat of the bar in the wrong place. Pause the track exactly on that beat, then hold `Shift` and click **Q**. This moves the bar lines, and SLKTR remembers them.

If the tempo is exactly half or double what you expect, leave it. **SYNC** handles that.

## Save places in a track

Turn on **Q** first if you want your cues and loops to land on the nearest beat.

### Cue point

Each deck has one cue point.

- **Save it:** hold `Shift` and click **CUE**, or press `A` for Deck A and `H` for Deck B.
- **Go to it:** click **CUE**, or press `G` for Deck A and `J` for Deck B.

### Hot cues

Each track has four hot cues. SLKTR saves them with the track.

- **Save one:** click an empty hot cue.
- **Go to it:** click it again. If the deck is playing, it keeps playing.
- **Clear it:** right-click it, or hold `Shift` and click.

## Repeat a part with a loop

1. Click **1/2** or **2x** to choose the length: 1, 2, 4, 8, 16 or 32 beats.
2. Click the middle button, or press `N` for Deck A or `Shift` + `N` for Deck B, to start the loop.
3. Click it again to carry on with the track.

You can change the length while the loop plays. The track needs to be analyzed first. With one deck on screen, `N` uses that deck. Auto loop needs a track, so it does nothing on a **LIVE** deck.

To choose the exact start and end yourself:

1. At the start, hold `Shift` and click **1/2**.
2. At the end, hold `Shift` and click **2x**.
3. Press `Shift` + `L` for Deck A, or `Shift` + `O` for Deck B, to turn the loop on or off.

To repeat the whole track, press `L` for Deck A or `O` for Deck B.

## Shape the sound

Each deck has four sound bands: **SUB**, **BASS**, **MIDS** and **TOPS**. You can also choose [other bands](#choose-the-isolator-mode).

| Action | Deck A | Deck B |
| --- | --- | --- |
| Cut a band until you press again | `1` `2` `3` `4` | `5` `6` `7` `8` |
| Cut a band while you hold the key | `Z` `X` `C` `V` | `Shift` + `Z` `X` `C` `V` |

The keys go from the lowest band to the highest.

Set **GAIN** so both decks sound equally loud. It changes the level before the sound bands and your headphones, from -12 to +12 dB. Normal is straight up. If **CLIP** lights up, turn something down, then click the light to reset it.

**A VOL** and **B VOL** are the volume of each deck, from silent to normal (0 dB). Press `Tab` to see them, or choose **VOL** above the deck's top-right knob. SLKTR remembers the switch. Turning a volume fader down also stops that deck's sound from reaching the effects, but you still hear the deck in your headphones.

A **LIVE** deck has no **GAIN | VOL** switch. When its volume is down and its fader is hidden, a yellow **A VOL** or **B VOL** label appears under **GAIN**. Click it to close the library and show the fader.

> **Try it:** hold `X` to take the bass out of Deck A. Release it on the first beat of the next bar.

## Set how the decks and mixer feel

Open Settings and choose **Decks & Mixer**.

![The Decks & Mixer page with eight numbered controls](images/settings-mixer.webp)

The top card holds the isolator settings. Its preview shows the frequency range of each band, with a fader and a knob marked in dB.

1. **Isolator Mode.** See [Choose the isolator mode](#choose-the-isolator-mode).
2. **Crossovers · Hz.** The frequencies where one sound band hands over to the next. Drag a number up or down, or turn the wheel over it. **Reset** goes back to the normal splits of the mode.
3. **Default Pitch Range.** **±8%** or **±12%**, used each time SLKTR starts.
4. **Crossfader Curve.** **Blend**, **Cut** or **Linear**. SLKTR remembers your choice.
5. **Cut-in Lag.** How far you move the crossfader from one end before you hear the other deck, from 0 to 25%. Normal is 1%.
6. **Curve graph.** Shows the level of each deck across the crossfader.
7. **Vinyl Start.** How long a deck takes to reach full speed after **PLAY**, from 0 to 2000 ms. Normal is 10 ms.
8. **Vinyl Brake.** How long it takes to stop after pause, from 20 to 2000 ms. Normal is 80 ms.

The **ISOLATOR PREVIEW** shows the bands of the mode, from **-∞** (silent) through **0** (normal) to the most boost. It does not change the sound. **Reset to Default** puts this page back. Cue jumps stay instant, whatever the ramps are.

### Choose the isolator mode

Choose **Sound System**, **Club** or **Standard** under **Isolator Mode**. It changes both decks, and SLKTR remembers it.

| Mode | Bands | Splits | Most boost |
| --- | --- | --- | --- |
| **Sound System** | **SUB**, **BASS**, **MIDS**, **TOPS** | 90, 300 and 3000 Hz | +12 dB |
| **Club** | **LOW**, **LO-MID**, **HI-MID**, **HIGH** | 250, 1000 and 3500 Hz | +6 dB |
| **Standard** | **LOW**, **MID**, **HIGH** | 300 and 3000 Hz | +6 dB |

In **Standard**, **LOW** covers both **SUB** and **BASS**, so the first two band keys do the same thing. The fourth knob in the mixer becomes **FILTER**. A controller knob or fader assigned to **SUB** does nothing in **Standard**; use the one assigned to **BASS** for **LOW**.

Your settings for each band stay stored when you change mode. A band above +6 dB plays at +6 dB in **Club** and **Standard**, and goes back to its own level in **Sound System**. Your own crossovers stay when you change mode.

## Mix from one deck to the other

### With the crossfader

Drag the crossfader towards the deck you want to hear, or click **A** or **B** beside it for a smooth fade. Double-click it to return to the middle.

Click **BLEND** in the top bar to change how it behaves, or choose it in [Decks & Mixer](#set-how-the-decks-and-mixer-feel). A controller can change it too. SLKTR remembers your choice.

| Setting | Good for |
| --- | --- |
| **BLEND** | Smooth, even mixes |
| **CUT** | Fast cuts and scratching |
| **LINEAR** | A straight fade, a little quieter in the middle |

### With one button

SLKTR can do the whole mix for you.

1. Load the next track, or add tracks to the [queue](library-and-autodj.md#plan-your-set-with-the-queue).
2. Press the arrow button at the top of the playing deck, or press `F3` for Deck A and `F4` for Deck B.

SLKTR waits for the next bar, then mixes. Press the button again before it starts to cancel. The round arrow beside it picks a different next track.

Press `F5` to start the mix without waiting for the bar.

### Choose how it mixes

Click the arrow beside **MIX** in the top bar.

![The mix settings with three groups of buttons](images/mix-settings.webp)

1. **Style.** How one track gives way to the other.
2. **Length.** The number of beats or seconds. **CUT** always takes one beat.
3. **BPM match.** How far SLKTR may change the next track's speed to match. Choose **OFF** to leave the speed alone.

| Style | What you hear |
| --- | --- |
| **BLEND** | Both tracks fade across evenly. |
| **BASS** | The bass swaps from one track to the other in the middle of the mix. |
| **ECHO** | The old track disappears into the echo. |
| **FILTER** | The old track gets thinner until it is gone. |
| **CUT** | A quick change. |

Turn on **MIX** to make the crossfader's **A** and **B** buttons use this style too. To let SLKTR choose and mix every track, see [AutoDJ](library-and-autodj.md#let-autodj-play).

## Listen ahead in your headphones

You need a second output for your headphones. Set it up in [Audio Setup](audio-setup.md#set-up-your-headphones).

1. Press the headphone button for the deck you want to hear.
2. Turn **CUE MIX** left to hear only that deck, or right to hear only the main mix.
3. Set the volume with **PHONES**.

Turn on **SPLIT** to hear the main mix in your left ear and the cued deck in your right ear. SLKTR remembers it.

## Copy a track to the other deck

**Instant double** puts the same track on the other deck at the same position. Use it to repeat a phrase by hand, or to try a cue without stopping the music.

Pause the other deck first. Then press the button with two discs, or press `Alt` + `→` to copy from A to B, and `Alt` + `←` to copy from B to A.

It does not work with one deck on screen, with a **LIVE** deck or during an automatic mix.

## Play from a turntable or another player

Click **LIVE** on a deck to play sound from an input on your audio interface. The sound goes through the same bands, effects and crossfader as a file.

![A deck on LIVE with ten numbered controls](images/deck-live.webp)

1. **FILE / LIVE.** Switch back to **FILE** to play music from your library.
2. **Waveform and level meters.** Show the sound coming in.
3. **IN.** Choose the input device.
4. **OK / DROPS.** **DROPS** means some sound was lost. Click it to reset the counter. If it comes back, choose a larger [buffer](audio-setup.md#buffer-size).
5. **ON / OFF and MUTE.** Stop listening to the input, or silence it for a moment.
6. **Quick settings.** Ready-made settings for a cable from another program, a turntable, a microphone or a clean line. The icons beside them save or reset your own.
7. **HPF.** Removes deep rumble.
8. **RIAA.** Corrects the sound of a turntable on a line input. Leave it off with a phono input or preamp. It is off each time SLKTR starts.
9. **WIDTH.** Makes the sound narrower or wider. **0%** is mono.
10. **BUF.** Turn it down for less delay, or up to stop crackles.

**RIAA** works without DVS. It corrects the tone, not the level. **GAIN** adds at most 12 dB, so a turntable on a line input needs more gain from your interface. See [Turntables need a phono preamp](audio-setup.md#turntables-need-a-phono-preamp).

If the input device of a **LIVE** deck is unplugged, the deck stays on **LIVE**, silent. When you plug it in again, the sound comes back by itself.

To control your digital tracks with special records, see [Timecode Vinyl](timecode-vinyl.md).

## Use one deck

Press `\` to show one large deck. This suits playing one tune after another and working the effects.

![The window with one large deck and the mixer](images/one-deck.webp)

- `Space`, `N`, `1` to `4` and `Z` `X` `C` `V` control the deck on screen.
- **MIX** brings in the next track. SLKTR loads it on the hidden deck, mixes, then shows it.
